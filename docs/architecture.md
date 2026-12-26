# wabot-deploy — Arquitectura

Este documento describe **lo que el nodo hace hoy** y por qué está hecho
así. La §10 guarda el registro de decisiones por hito: lo que se decidió,
y —más útil— dónde la realidad contradijo el plan.

Premisa que ordena todo lo demás: **el framework es nuestro**. En cada
decisión la pregunta no es "¿cómo esquivo esta limitación?" sino "¿esto
es una capacidad genérica que le falta a wabot-rust, o es producto de
wabot-deploy?". Cuando es lo primero sube al framework y lo hereda
cualquier otra app; cuando es lo segundo se queda aquí.

---

## 1. Qué es

Un **binario único** que se instala en un nodo Linux y lo convierte en
una plataforma de despliegue de contenedores: el equivalente mononodo de
wabot-cloud + wabot-console, sobre infraestructura propia.

| wabot-cloud | wabot-deploy |
| --- | --- |
| Kubernetes multi-nodo (UpCloud) | containerd + crun, un nodo |
| Harbor | registry OCI embebido sobre el content store de containerd |
| ingress-nginx + cert-manager | edge embebido: TLS, routing por host, ACME |
| Postgres | SQLite |
| Node.js / TypeScript | Rust / wabot-rust |
| N procesos y pods de sistema | 2 procesos: `containerd` + `wabot-deploy` |

Objetivo transversal: **RAM mínima**. El presupuesto era < 40 MB RSS para
`wabot-deploy`; la medida en el nodo es **13 MB**, más ~20 MB de
containerd y ~11 MB de shim por contenedor corriendo (§9.2). El shim es
Go y no es nuestro.

Lo que sabe hacer:

- Instalarse solo: preflight, containerd + crun, plugins CNI, unidad de
  systemd, certificado y arranque.
- Terminar TLS con certificados de Let's Encrypt que obtiene y renueva
  solo, y enrutar por hostname a contenedores o a su propia consola.
- Correr contenedores con red por proyecto, puertos publicados y HTTPS
  por servicio.
- Recibir imágenes como registry OCI, convertir cada push en una release
  y volver a una anterior con un botón.
- Cuentas, invitaciones por enlace y permisos de nodo y de proyecto.
- Actualizarse a una release publicada, cuando alguien lo pide.

---

## 2. El reparto: framework vs producto

### 2.1 Lo que subió al framework

Ninguno de estos cambios es específico de containerd ni de despliegues.
Todos le faltaban a cualquier app wabot-rust que quisiera correr
self-hosted en una VM. Están en `wabot 0.2`, publicado en crates.io.

| # | Cambio | Por qué era del framework |
| --- | --- | --- |
| **F1** | `#[max_body(N)]` y endpoints `#[raw]` | 1 MiB fijo y siempre `(200, Json)` bloqueaba subidas, descargas y SSE |
| **F2** | TLS y apagado grácil en el servidor REST | ninguna app podía servir HTTPS |
| **F3** | `wabot-feature-sqlite` + `wabot-addon-async-sqlite` | `pg` era el único backend: sin esto no hay despliegue embebido ni tests sin base de datos externa |
| **F5** | Cancelación cooperativa y `sd_notify` | el `ProjectRunner` no entregaba señal de cancelación: la fase de drain no tenía a quién esperar |
| — | `#[view]` recibe la petición real | un middleware de UI veía **cero cabeceras** (§10.7) |
| — | `#[patch]`, `#[head]`, `RequestBuilder::form()` | métodos que faltaban, y un cuerpo de formulario a mano es donde se pierde el escapado |

Lo que era F4 —el edge— se quedó en la app, a propósito. El listener TLS
con resolver dinámico es genérico y subió como F2; el resto —qué host va
a qué contenedor, cuándo pedir un certificado, cómo se persisten las
rutas— está acoplado al modelo de despliegue. Un `wabot-feature-edge` con
traits `RouteTable`/`CertStore` sonaba limpio, pero sería una abstracción
diseñada con un solo consumidor.

### 2.2 Lo que explícitamente no hicimos

- **No un `wabot-feature-containerd`.** Es el producto.
- **No un segundo stack HTTP.** El edge es un `axum::Router` cuyo
  fallback despacha por `Host`.
- **No middleware que decore la respuesta.** Sigue siendo solo-rechazo;
  lo que haya que decorar va en un layer de tower.

---

## 3. El nodo: instalación y arranque

`wabot-deploy install` es una secuencia de pasos idempotentes. Cada uno
se registra en `node_state`, así que `doctor` puede contar la historia.

| # | Paso | Qué hace |
| --- | --- | --- |
| 1 | `preflight` | Linux, root, arch, systemd, cgroup v2 unified, overlayfs, :80 y :443 libres, disco |
| 2 | `layout` | `/etc/wabot-deploy/`, `/var/lib/wabot-deploy/{db,certs}`, modo 0700 |
| 3 | `config` | escribe `config.toml` si no existe |
| 4 | `database` | crea la BD y aplica migraciones |
| 5 | `runtime` | containerd, crun y los plugins CNI desde los tarballs oficiales, con checksum |
| 6 | `binary` | copia el ejecutable a `/usr/local/bin` si difiere |
| 7 | `service` | escribe la unidad, `daemon-reload`, `enable` |
| 8 | `certificate` | con dominio, orden ACME síncrona; sin dominio, CA local + hoja autofirmada |
| 9 | `start` | `systemctl restart`, que espera al `READY=1` |
| 10 | `report` | dónde está la consola y el token de setup |

**El ledger registra, no decide.** Es la lección que costó tres bugs
(§10.5, §10.8): cada paso es convergente por dentro —pregunta por la
cosa, no por la historia— así que saltárselo porque una ejecución
anterior dijo "hecho" solo produce respuestas viejas. El caso peor fue
un nodo que se quedó sin los plugins CNI porque `Step::Runtime` ya
estaba marcado de antes de que ese paso los incluyera.

### 3.1 Certificado o nada, pero después de arrancar

**El reto HTTP-01 lo contesta el nodo corriendo.** La respuesta se
guarda en la base de datos y se sirve en :80 desde `serve`, así que en
una máquina donde el nodo nunca ha arrancado no hay nada que conteste a
la autoridad y la orden solo puede terminar `Invalid`.

Por eso el certificado es el **último** paso, después del arranque. Y
por eso `install` no pide la orden él mismo: **mira**. El bucle de
renovación del nodo corre en cuanto arranca y instala lo que obtenga en
su resolver vivo; el instalador consulta la base cada dos segundos
durante minuto y medio y reporta. Pedirla por su cuenta —lo que hacía
antes, con un resolver propio— dejaba el certificado en la base y al
nodo sirviendo el viejo hasta su siguiente pasada.

Con eso, `install --domain X` **falla** si el certificado no llega:
código 1, la razón que el bucle dejó anotada, y el nodo **sigue
corriendo** y reintentando —la consola es la página donde alguien iría a
arreglar el dominio, y pararla sería quitársela—. Un install que reporta
éxito mientras sirve un certificado que ningún navegador acepta es un
fallo que se descubre después, en un navegador, con nadie delante.

Si nada arrancó el nodo —`--no-start`, `--no-system`, o una máquina sin
gestor de servicios— no falla: dice que el certificado se pedirá en el
primer arranque. Nada podía haber contestado el reto, así que culpar al
operador del orden de los pasos sería el error de antes al revés.

La salida sigue existiendo y hay que pedirla, pero dice otra cosa:
`--self-signed`. `--allow-self-signed` significaba «termina aunque el
certificado no llegara», y dejaba al nodo pidiéndoselo a una autoridad
pública dos veces al día para un nombre que no puede tener — cinco fallos
por hora bloquean la cuenta para todos los nombres de la máquina. Así que
la bandera apaga ACME y lo escribe en el fichero. Un DNS que solo está
propagándose no necesita bandera: el install dice qué falta y el nodo
sigue pidiéndolo.

### 3.2 crun, no runc

crun es C sin recolector de basura: **300 KB de binario frente a 15 MB**,
y arranca contenedores un 15–25 % más rápido. Con el API nativo de
containerd el runtime se elige **por contenedor**, no en la configuración
global:

```
Container.runtime = Runtime {
    name:    "io.containerd.runc.v2",       // el shim, no el runtime
    options: Any(containerd.runc.v1.Options {
        BinaryName:    "/usr/local/bin/crun",
        SystemdCgroup: true,
    }),
}
```

El shim `runc.v2` está mal llamado: es el shim para runtimes compatibles
con la CLI de runc, y `BinaryName` elige cuál. Consecuencia práctica: un
containerd preexistente —el que instaló Docker, por ejemplo— nos sirve
sin tocarle la configuración.

**`SystemdCgroup` sale de lo que corre la máquina**, no de una
constante. Con el driver de systemd el runtime le pide a systemd por
D-Bus que cree el slice del contenedor; en un nodo sin systemd eso es
imposible y crun falla con `cannot open sd-bus: No such file or
directory`, que no nombra ni a systemd ni al ajuste que lo pidió. Con
cgroupfs el runtime escribe la jerarquía él mismo. Los límites de
memoria y la contabilidad de OOM funcionan en los dos casos: lo que
decide el driver es *quién* crea el cgroup.

Ojo: `containerd-client` no vendoriza ese proto. Lo generamos nosotros
con prost.

### 3.3 Qué supervisa el nodo

systemd o **OpenRC** — Alpine es una máquina que este producto debería
querer: musl, un binario estático y un sistema base que deja el
presupuesto de RAM para lo que hace el trabajo. `bootstrap::init` sabe
dónde va un fichero de servicio, cómo se habilita, cómo se reinicia y
cómo preguntar si corre; **no** sabe qué dice ese fichero, porque una
unit y un script de init para el mismo servicio no comparten nada más
que la intención. Cada servicio trae sus dos textos.

Detección: `/run/systemd/system` primero —existe solo cuando systemd es
PID 1, a diferencia de `/usr/bin/systemctl`, que es solo un paquete—,
luego `/run/openrc`.

Sin ninguno de los dos, `install` escribe todo y **dice** que arrancarlo
es cosa tuya. Lo que no puede hacer es fingir que registró algo.

En OpenRC ambos servicios usan `supervise-daemon` con `respawn_max=0`,
que es la mitad de `Restart=always` que OpenRC no da por defecto. El
script del nodo declara `want containerd`, no `need`: un nodo cuyo
containerd gestiona otra cosa tiene que arrancar igual y decir qué pasa
en una página que alguien pueda leer, en vez de negarse a arrancar justo
lo que se lo iba a contar.

Y tres cosas que una distribución con systemd ya hizo por ti, y Alpine
no: montar la jerarquía de cgroups —`install` activa el servicio
`cgroups` de OpenRC, porque containerd lo declara como dependencia—,
cargar `overlay`, que se intenta con `modprobe` y se anota en
`/etc/modules`, y traer `iptables` e `iproute2`.

Los dos últimos son programas, no bibliotecas: el plugin bridge de CNI
enmascara con `iptables` y portmap escribe DNAT con él, y la creación
del netns por contenedor es `ip netns add`. Sin ellos todo instala bien
y el primer despliegue falla con `failed to locate iptables` en una
página que nadie asocia con la instalación. Así que `install` los pone
con el gestor de paquetes de la máquina —`apk`, `apt-get`, `dnf`— y, si
no hay ninguno, dice el comando exacto.

Es la excepción a "descargamos los tarballs oficiales": containerd, crun
y los plugins CNI llevan versión elegida por nosotros; iptables e
iproute2 son parte del sistema operativo, y llevar nuestra copia sería
pelearse con el kernel de la máquina.

La comprobación de `ip` le pide que haga el trabajo (`ip netns list`) en
vez de buscar el fichero: busybox trae un `ip` sin `netns`, y un chequeo
que solo buscara el nombre pasaría justo en las máquinas que fallan
después.

### 3.4 La unidad de systemd

Corre como **root**: necesita el socket de containerd, escribir en
`/var/lib/wabot-deploy` y enlazar :443. `Type=notify`, para que
`systemctl start` no vuelva hasta que el nodo sirve de verdad.

**Sin `PrivateTmp`, `ProtectHome` ni `ProtectSystem`**, y el motivo no es
pereza: ponen la unidad en su propio mount namespace, que systemd deja
*esclavo* del host — los montajes entran, no salen. El bind mount de
`/run/netns/<id>` se quedaba dentro y el shim de containerd, en otra
unidad, veía solo el fichero vacío que `ip netns` deja debajo. Un demonio
cuyo trabajo es construir namespaces y montajes para la máquina no puede
estar escondido del árbol de montajes de la máquina. Hay un test que
impide que vuelvan.

### 3.5 Composición de `serve`

```rust
ProjectRunner::new(container)
    .service_with_cancel("reconcile",  |c| reconcile_then_wait(deployer, c))
    .service_with_cancel("edge-https", |c| edge::serve_https(edge, resolver, c))
    .service_with_cancel("edge-http",  |c| edge::serve_http(port, db, c))
    .service_with_cancel("acme",       |c| acme::renewal_loop(db, config, resolver, wake, c))
    .run()
```

El primer servicio que termina tumba el proceso — que es lo correcto: un
nodo cuyo :443 murió no debe seguir pareciendo sano. De ahí que
`reconcile` espere la cancelación en vez de volver: reconciliar termina,
y un servicio que termina se lleva el nodo.

Antes de todo eso, `settle_after_restart` cierra la actualización que el
proceso anterior no pudo cerrar (§8).

---

## 4. El edge

```
                    :80                          :443 (rustls, vía F2)
                     │                                │
          ┌──────────┴──────────┐          ┌──────────┴───────────┐
          │ reto ACME http-01   │          │ SNI → nuestro resolver
          │ resto → 308 https   │          │      (tabla certificate)
          └─────────────────────┘          └──────────┬───────────┘
                                            despacho por header Host
                    ┌─────────────────┬───────────────┼────────────────┐
              consola + API      registry /v2      app del user     404
              (in-process)       (endpoints raw)   (proxy hyper
                                                    → 10.42.x.y:p)
```

- **Despacho por `Host`, no por SNI.** Con HTTP/2 una conexión TLS
  transporta peticiones de varios hostnames. El SNI solo elige
  certificado. Y se lee `:authority` *y* el header, porque HTTP/2 usa el
  primero y HTTP/1.1 el segundo.
- **La consola y el API no salen a la red.** El `Router` es un
  `tower::Service` y se invoca con `oneshot`. Cero sockets.
- **Tabla de rutas en `ArcSwap`**, hidratada al arrancar y reemplazada
  entera en cada cambio.
- **Sin rutas configuradas, todo llega al plano de control**, para que un
  nodo recién instalado sea alcanzable en su IP pelada.
- **`hyper::upgrade::on()` en las dos patas** del proxy, con
  `copy_bidirectional` entre ellas. Un proxy que solo reenvía cuerpos
  parece terminado y rompe todos los WebSockets.
- **Al contenedor se le habla HTTP/1.1**, aunque el navegador negocie h2
  con el edge: son dos negociaciones separadas, y eso es justo lo que
  permite terminar HTTP/2 delante de una app que nunca aprendió más.
- **308, no 302**, en el redirect a HTTPS: el método y el cuerpo tienen
  que sobrevivir.

### 4.1 Certificados

`instant-acme`, no `rustls-acme`: su lista de dominios se fija al
construir la configuración y no hay API para añadir uno en caliente.

**Regla dura: `ResolvesServerCert::resolve()` es síncrono.** No se emite
nada dentro del handshake. Se emite al enlazar el hostname, que es cuando
lo conocemos, y se renueva en background. Eso además cierra el DoS de la
emisión bajo demanda: quien mande SNIs aleatorios no puede quemarnos el
rate limit.

- **Un certificado por hostname**, no uno con muchos nombres: HTTP-01 no
  emite comodines, y un certificado multi-nombre habría que reemitirlo
  —y podría fallar entero— cada vez que un servicio cambia de dominio.
- **El emisor guardado es la URL del directorio**, comparada exacta. Un
  `starts_with("acme")` hacía pasar por bueno un certificado de staging
  (§10.6).
- **La caducidad se lee del certificado**, no se asume: Let's Encrypt
  emite a 90 días hoy y ha dicho que lo acortará.
- **El challenge vive en la BD**, no en memoria: una orden puede estar en
  vuelo cuando el nodo se reinicia.
- **La ruta del challenge se resuelve antes del fallback que redirige.**
  Un 308 mandaría a la autoridad contra un certificado que aún no existe.
- **`Wake`** es cómo el resto del nodo pide una pasada ya: la emisión
  pertenece al bucle, que es quien tiene reintentos y backoff. Sin él, un
  hostname nuevo quedaba enrutado y sin TLS durante las 12 h que el bucle
  duerme (§10.10).

### 4.2 El dominio del nodo es estado, no configuración

Vive en la tabla `setting`; el `config.toml` es solo la semilla. Lo
almacenado gana, porque una consola que un fichero puede sobreescribir es
una consola cuyos cambios dejan de aplicar en el siguiente reinicio.

La página del nodo lleva el emisor actual, el último fallo de ACME y un
formulario para fijar el dominio —el mismo u otro—, que **comprueba el
DNS antes de aceptar**. Pedirle a una autoridad que valide un nombre que
no apunta aquí gasta uno de los cinco intentos por hora para que te digan
lo que una consulta te decía gratis.

Volver a correr el instalador con otro dominio renombra el nodo de
verdad: certificado que cubre el nombre nuevo, ruta de control-plane
vieja retirada, nueva escrita —solo si ya había rutas— y reinicio aunque
el binario no cambie, porque el edge lee sus nombres al arrancar. Un
`install` sin `--domain` **no** pisa lo que se cambió desde la consola.

---

## 5. El modelo

```sql
project      (id, slug, name, network_index)
service      (id, project_id, slug, image, env, desired_state,
              last_error, address, current_release_id)
port         (id, service_id, container_port, host_port, hostname)
release      (id, service_id, digest, reference, created_at)
config_revision  (id, service_id, env, created_at)
account      (id, username, password_hash, node_role)
membership   (account_id, project_id, project_role)
invitation   (token_hash, node_role, project_id, project_role, used_at, expires_at)
route        (host, upstream_kind, upstream_addr, service_id)
certificate  (domain, names, cert_pem, key_pem, issuer, issued_at, not_after)
registry_tag (repository, tag, digest)
push_token   (id, project_id, name, secret_hash, last_used_at)
update_run   (id, from_version, to_version, tag, status, step, detail, backup_path)
setting      (key, value, updated_at)
```

### 5.1 Red por proyecto

Un bridge por proyecto (`wd-<n>`) y un `/24` dentro de `10.42.0.0/16`.
Contenedores del mismo proyecto se ven entre sí; de proyectos distintos
no, y **no por ser dominios L2 separados**, que es lo que esto decía: el
nodo enruta entre sus bridges y lo hizo durante dos años. Los separan
las reglas del kernel (`infra::isolation`, §10.20). El índice se asigna
en el primer despliegue: hay 254, y un proyecto que no corre nada no
debería gastar uno.

Los plugins CNI se invocan directamente —el protocolo es "ejecuta este
binario con cinco variables de entorno y el config por stdin"— porque una
librería para eso es más dependencia que código.

**Un namespace de containerd, no uno por proyecto.** La separación es de
nombres y etiquetas. Un namespace por proyecto duplicaría el content
store, que es justo lo que el registry compartido existe para evitar. El
id de contenedor es `proyecto.servicio` — con punto, porque el regex de
containerd no acepta `--` y un punto no puede aparecer dentro de un slug,
así que el id se parte de vuelta sin ambigüedad.

### 5.2 Puertos

Una fila por puerto, dos columnas nullable. `container_port` es lo que el
proceso escucha dentro; `host_port` no nulo significa publicado en la IP
del nodo; `hostname` no nulo significa que responde HTTPS ahí. Las cuatro
combinaciones salen sin casos especiales, y la respuesta común a las dos
últimas es "no".

El hostname se verifica contra DNS **antes** de escribirse, comparando
contra el **dominio del nodo** y no contra su IP: el nodo no sabe de
forma fiable su dirección pública —detrás de NAT ve una privada— pero su
propio dominio ya resuelve a donde el mundo lo alcanza. Se intersecan los
conjuntos, así que un nombre con dos registros A sigue valiendo si alguno
coincide. El comodín se detecta sondeando una etiqueta aleatoria, porque
un registro comodín es invisible a una consulta directa.

**Las rutas se derivan, no se editan.** Son función de los puertos, los
servicios y sus direcciones, y el conjunto entero se recalcula tras cada
despliegue. La sincronización escribe siempre las filas del control
plane: el edge sirve la consola en todos los hostnames solo mientras la
tabla está vacía, así que la primera ruta de servicio habría dejado la
consola inalcanzable justo donde alguien iría a deshacerlo.

### 5.3 Estado observado, no recordado

El badge de un servicio sale de preguntarle a containerd, no de una
columna que alguien escribió al pulsar un botón. Un nodo que reporta lo
que le dijeron es un nodo que miente después del primer crash.
`Unknown` es un estado propio y distinto de `Not deployed`.

Reconciliar usa el mismo código que desplegar: por cada servicio que
debería estar corriendo, pregunta si lo está y despliega los que no.
Solo arranca cosas — un contenedor que ninguna fila reclama se deja en
paz y se reporta, porque borrar lo que el nodo no entiende es como un
reconciliador destruye datos.

### 5.4 Releases

**Una release es un digest, no una etiqueta.** Las etiquetas se mueven:
"vuelve al latest de ayer" no significa nada cuando el latest de ayer es
el de hoy. Y la actual está *marcada*, no derivada de "la más nueva",
porque un rollback hace que la actual sea una vieja.

**Dos historiales, a propósito.** Volver atrás una imagen y volver atrás
una configuración son intenciones distintas: lo normal es "esta build
está mal, corre la anterior, mantén los ajustes que arreglé".

### 5.5 Personas y permisos

Dos niveles porque hay dos clases de pregunta. "¿Puede crear proyectos,
invitar, mirar la memoria del nodo?" es del nodo: `admin` o `member`.
"¿Puede desplegar *aquí*?" es de un proyecto: `owner`, `deployer`,
`viewer`.

**Un administrador no es miembro de nada y llega a todo**: la pertenencia
responde la pregunta de proyecto y un admin nunca llega a esa pregunta.
Un nodo donde el operador tiene que añadirse a un proyecto para arreglarlo
es un nodo que lo deja fuera de lo que opera.

- **Un rol desconocido es el rol más pequeño.** Fallar hacia arriba una
  sola vez es una concesión silenciosa; hacia abajo es una negativa que
  alguien reporta.
- **Las decisiones son valores, no condiciones:** todo devuelve un
  `Access` y cada llamada pregunta por nombre (`may_deploy()`). La
  comparación escrita en treinta sitios es exactamente cómo una acaba sin
  una cláusula.
- **El filtro es la consulta, no la página.** Y "no es tuyo" responde
  idéntico a "no existe", o los nombres de todos los proyectos serían
  enumerables.
- **El invitado elige su propia contraseña.** El enlace lleva el derecho
  a crear una cuenta, una vez, antes de caducar. La cuenta se crea antes
  de gastar la invitación —un rechazo que el invitado puede arreglar no
  debe costarle el enlace— y gastarla es un `UPDATE … WHERE used_at IS
  NULL`.
- **No se puede** quitar al único owner de un proyecto ni degradar al
  único administrador del nodo: la vuelta atrás sería editar la base a
  mano.

El primer administrador se crea con un token que imprime `install`. La
alternativa —el primero que abra la web— es una carrera que pierde el
operador.

---

## 6. El registry

Los blobs entran directos al content store de containerd por su servicio
Content, y el manifest se convierte en un image record. Así una imagen
empujada **ya es** la imagen que el runtime corre: ni una segunda copia
en disco, ni un paso de importación. Ésa es la razón de escribir esto en
vez de correr un registry en un contenedor al lado, que guardaría cada
capa dos veces en un nodo cuyo diseño entero va de no hacer eso.

Cuatro cosas críticas:

1. **Registry y workloads en el mismo namespace de containerd**, o el
   contenido no es visible entre ellos y se pierde el ahorro.
2. **Un lease por subida, que caduca a las 24 h.** Entre el commit de un
   blob y el manifest que lo nombra, el blob no tiene referencias y el
   siguiente pase de GC se lo lleva — y en un nodo con una base de datos
   hay uno por minuto. Estaba escrito aquí desde el principio y no estaba
   hecho: el 2026-11-14 node-0 guardó un manifest al que le faltaban 8 de
   sus 10 blobs, el push respondió que todo bien, y el fallo apareció
   horas después en otro nodo. Por eso el `PUT` del manifest, además,
   pregunta por cada blob después de guardarlo y responde
   `MANIFEST_BLOB_UNKNOWN` si falta alguno: el push falla en la terminal
   de quien empuja, y repetirlo manda lo que falta.
3. **Labels de GC con las convenciones de containerd**
   (`containerd.io/gc.ref.content.*`). Inventar las nuestras rompe `ctr`,
   `nerdctl` y el propio GC.
4. **Un GET se sirve en trozos, nunca entero.** El plan era leer del
   filesystem; se sirve del stream del servicio Content, pieza a pieza,
   que cuesta CPU y no memoria. Entero, una capa de 400 MB llevó el
   proceso de 27 a 427 MB en la VM, y la de 674 MB que otro nodo le pidió
   a node-0 era más de los 481 MB que tenía libres.

La sesión de subida es de containerd, no nuestra: su escritura de
contenido es una transacción con nombre, reanudable por ref y offset. Así
que el id de la subida **es** el ref y el módulo no guarda estado entre
peticiones.

**El índice de etiquetas es nuestro** (`registry_tag`), no el de
containerd: compartir el *contenido* es el diseño, compartir el *espacio
de nombres de etiquetas* no lo era, y un `ctr images tag` hacía que el
registry dijera "ya lo tengo" de imágenes que nadie había empujado.

**Un push deja blobs, no snapshots.** El servicio Transfer desempaqueta
como parte de un pull; pedirle transferir una imagen del store a sí misma
reporta éxito y no desempaqueta nada (probado en el nodo, dos veces). Así
que lo hacemos como lo hace un unpacker: por cada capa, preparar un
snapshot sobre la cadena, aplicar el diff y comprometerlo bajo el chain
ID que el runtime buscará.

Autenticación: **token de push por proyecto**, aceptado como contraseña
Basic, que es lo que `docker login` y `ctr push` saben mandar.

---

## 7. La consola

Server-rendered con `rsx!` de hypertext, sin build step — la forma
correcta para algo que tiene que funcionar en una caja de menos de un
giga. El navegador lleva un runtime pequeño, el del framework, que pide
la página y cambia en su sitio lo que difiere de la respuesta anterior.

**hypertext y no Maud** por una razón: valida nombres de elemento *y* de
atributo en tiempo de compilación. Maud compila `<dvi klass="x">` y emite
el HTML malformado.

- **Formularios planos: POST y 303.** La defensa CSRF es `SameSite=Lax` en la cookie en vez de un token que
  enhebrar por cada formulario. Los errores vuelven en un parámetro de
  query: un formulario rechazado no es secreto, y así no hay estado con
  tiempo de vida.
- **El middleware anota, no rechaza.** Un rechazo del framework es un
  cuerpo JSON, y para un navegador la respuesta correcta es la página de
  login. Así que el middleware siempre tiene éxito —lee la cookie y, si
  nombra una sesión viva, asigna la cuenta a `Auth`— y cada vista decide.
  Consecuencia: **el POST es la frontera, no la página**; cada endpoint
  que muta vuelve a comprobar, y hay un test por endpoint que lo fija.
- **El marco lleva datos propios, no prestados.** `Frame` copia usuario,
  proyectos y ruta: el marco nombra el proyecto actual mientras la página
  dibuja ese mismo proyecto, y el cierre que construye `rsx!` captura por
  movimiento.
- **La URL es la selección de proyecto**, no una preferencia guardada, y
  el selector es un formulario con botón en vez de un `<select>` que
  navega.
- **Un nodo, en plural.** Hay uno y se lista como una lista de uno: la
  forma de la página es la que recibiría un segundo, y una lista que
  empieza siendo página de detalle no se convierte en lista sin romper
  todos los enlaces.

### 7.1 La memoria, atribuida en vez de sumada

"Usada" es un número que muestra cualquier herramienta y sobre el que
nadie puede actuar. Lo que necesita quien opera este nodo es qué parte es
la plataforma y qué parte es lo que desplegó. Cinco líneas:
wabot-deploy, containerd, los shims, los contenedores y todo lo demás.

Los shims van aparte: existen *porque* hay un contenedor, pero son coste
del runtime, no de la imagen.

**Las partes no cuadran, y decirlo es el punto.** El `memory.current` de
un contenedor incluye su page cache, que también cuenta en el `Cached`
del sistema; el RSS de dos procesos cuenta dos veces las páginas
compartidas. "Todo lo demás" es un resto, no una medida. La alternativa
es un número que cuadra exacto y no significa nada. La página lo dice en
voz alta debajo de la tabla.

Se lee de `/proc` y del árbol de cgroups, sin crate intermedio, y el
cgroup de un contenedor se encuentra por el pid de su tarea, no
adivinando la ruta.

**La página se pide a sí misma cada dos segundos** mientras alguien la
mira (`layout::live`), y solo se toca la cifra que cambió. Las tres que
tenían un stream propio dibujaban cada dato dos veces, una en el servidor
y otra en el script, y un estado que necesitaba un elemento nuevo no
llegaba nunca.

---

## 8. Actualizaciones

El nodo se trae una release publicada en GitHub **cuando alguien se lo
pide**. Nada de esto corre por temporizador: un nodo que se actualiza
solo es un nodo que reinicia todo lo que lleva encima en un momento que
nadie eligió.

**El orden de los pasos es la seguridad:**

1. Descargar el `.sha256` y el binario, y compararlos.
2. Ejecutar lo descargado con `--version` y exigir que diga lo que el tag
   promete. Esto caza dos cosas que el checksum no ve: un binario para
   otra arquitectura o libc, y un release cuyo asset no coincide con su
   tag.
3. Copiar la base con `VACUUM INTO` —no copiando el fichero: SQLite se
   está escribiendo mientras tanto— porque la migración es el único paso
   que devolver el binario viejo no deshace.
4. `rename` atómico, dejando el anterior como `.previous`.
5. Reiniciar.

**El reinicio se hace desde fuera del cgroup.** Un `systemctl restart`
lanzado desde dentro de la unidad se mata a sí mismo al parar la unidad;
`systemd-run --on-active=1` crea una unidad transitoria que sobrevive. En
OpenRC no hay tal cgroup, pero el comando muere igual con la sesión de su
padre, así que se le da una propia con `setsid`.

**Quién informa del resultado.** El último paso reemplaza el proceso, así
que la fila queda en `restarting` y la resuelve el nodo que vuelve,
comparando su propia versión con la que la fila decía. Por eso ese estado
vive en la base y no en memoria: la página que el navegador recarga
después la sirve el binario *nuevo* leyendo lo que escribió el viejo. Si
vuelve en otra versión, la página dice *Failed* con la versión real en
vez de un éxito falso.

**Las notas de cada release** se leen en la consola. Vienen en Markdown y
se parsean a *estructura*, no a HTML: `rsx!` escapa cada valor, así que
una nota que contenga `<script>` es un párrafo que dice `<script>`. Solo
los enlaces `http(s)` son enlaces. El catálogo se cachea quince minutos
—GitHub permite sesenta peticiones sin autenticar por hora y por IP— con
un botón para preguntar otra vez.

**Lo que todavía no hace:** no reescribe la unidad de systemd, así que un
release que la cambie tiene que decir en sus notas que hay que volver a
correr `install`. Y no hay botón de rollback: volver atrás una migración
no es una operación de ficheros, que es para lo que está la copia.

---

## 9. Dependencias y presupuesto

### 9.1 Lo que hay dentro

```toml
wabot = { version = "0.2", default-features = false, features = [
    "rest", "rest-tls", "sqlite", "ui-hypertext", "tracing-format",
] }

hyper / hyper-util / http-body-util    # el proxy y el cliente de updates
hyper-rustls                            # raíces empaquetadas, ring
instant-acme                            # ACME, default-features = false + ring
rcgen + x509-parser                     # CA local y hojas autofirmadas
containerd-client + tonic + prost       # el API nativo de containerd
oci-spec                                # specs OCI tipadas
arc-swap                                # la tabla de rutas
hypertext                               # el renderizador de la consola
rusqlite (vía el framework, bundled)    # SQLite dentro del binario
sha2, base64, toml, serde, clap, tokio
```

`default-features = false` en el framework es obligatorio: el default
arrastra todo el stack LLM.

**Un solo backend criptográfico.** `instant-acme` trae `aws-lc-rs` por
defecto y el framework fija `ring`; con los dos activos rustls se niega a
elegir y **panica en el primer uso** — o sea, en un nodo real, no solo en
tests. Además aws-lc-rs necesita cmake, lo que rompería la propiedad de
"compila en una máquina pelada".

`tokio` con features explícitas, no `"full"`, y `worker_threads` acotado:
el default es un worker por core, y en un nodo de 16 son 16 stacks para
un plano de control que casi no hace CPU.

### 9.2 Dónde está de verdad la RAM

| Componente | Coste | ¿Lo cambia crun? |
| --- | --- | --- |
| `containerd-shim-runc-v2`, uno por contenedor | **~11 MB RSS, persistente** | **No** |
| El proceso del runtime (`crun`/`runc`) | efímero | Sí — 300 KB vs 15 MB, y 15–25 % menos latencia |
| `wabot-deploy` | 13 MB medidos | — |
| `containerd` | ~20 MB | — |

crun gana en tamaño de binario, en latencia de arranque y en la memoria
pico de cada `create`, **no** en el residente por contenedor. El suelo
persistente es el shim, y es Go. Si algún día estorba, el shim `runc.v2`
agrupa contenedores en un solo proceso según labels — es lo que hace CRI
para meter todos los contenedores de un pod en un shim. No hace falta con
una réplica por servicio.

### 9.3 Cómo se construye y se despliega

- `cargo build --profile node` — LTO fino, cuatro unidades de codegen. Es
  lo que usa `scripts/deploy.sh`, que compila **en el nodo** por SSH: un
  build de `release` en una VM de un núcleo se lleva la máquina por
  delante, rustc tira de swap hasta que sshd deja de contestar.
- `cargo build --release` — LTO completo, una unidad, sin símbolos. Es lo
  que construye CI para publicar.
- **Un tag es el disparador, y el tag es la versión.** El workflow
  comprueba que el tag y el `Cargo.toml` coincidan antes de construir.
- **musl estático**: un build con glibc lleva como suelo la versión del
  runner, y las máquinas donde esto aterriza no siempre son más nuevas.
  El coste es un asignador más lento bajo mucha concurrencia; este nodo
  hace de proxy y escribe SQLite, no es esa carga.

---

## 10. Registro de decisiones

Un apartado por hito: qué se decidió, y dónde la realidad contradijo el
plan. Las lecciones que se repiten están arriba, en su sección.

### 10.1 A1 — cancelación, systemd, TLS (framework)

`Cancel` es un canal `watch`, no un flag: un flag hay que sondearlo y un
listener parado en `accept()` nunca llega a sondearlo. **Latched, no un
flanco**, para que un servicio que arranca durante un apagado en curso no
espere una segunda cancelación que no llegará.

**El runner no esperaba a sus servicios**: la rama de señal del `select!`
soltaba el `select_all` entero y con él todos los futures. Ese era el bug
de fondo. Ahora van a un `JoinSet` y se drenan bajo timeout.

En TLS: ALPN lo pone el framework —olvidarlo es invisible, todo funciona
pero todos los clientes negocian HTTP/1.1—, y
`serve_connection_with_upgrades`, sin lo cual todo WebSocket sobre TLS
falla y *solo* sobre TLS.

### 10.2 A2 — SQLite (framework)

`created_at` es INTEGER de epoch-millis: SQLite no tiene tipo fecha y la
paginación keyset compara esa columna constantemente.

`PRAGMA case_sensitive_like=ON` no es cosmético: el `LIKE` de SQLite es
insensible por defecto y sensible en todo lo demás donde corre el
framework, así que el mismo `Query` significaría cosas distintas según el
backend.

**Hallazgo colateral que valía el desvío:** la feature `macros` de sqlx
arrastra `sqlx-sqlite`, así que **todas las builds solo-Postgres venían
compilando un driver de SQLite** que nadie usaba.

### 10.3 A3 — cuerpos crudos (framework)

`#[raw]` es un atributo hermano, no un flag dentro de `#[get(...)]`: así
la gramática de la ruta sigue siendo "una ruta, o nada". Lo que importa
del wrapper es el **orden**: parte la petición, corre los middlewares
sobre las `Parts` y la reensambla — de ahí que los guards sigan
corriendo y los extractores de axum funcionen dentro del handler.

Dos errores de compilación deliberados, verificados compilándolos:
`#[raw]` + `#[max_body]` juntos (un endpoint crudo no bufferiza, así que
un límite es una creencia falsa sobre el código), y cualquiera de los dos
sin atributo de ruta (compilarían en silencio y no se montarían nunca).

### 10.4 M0 — el esqueleto

Binario de 4,2 MB y 7 MB de RSS. Cuatro decisiones que no estaban en el
plan: el plano de control escuchaba en loopback mientras no hubo
autenticación; `deny_unknown_fields` en todo el `config.toml` —una errata
deja al operador creyendo que cambió algo—; `/healthz` y `/readyz`
separados; y el ledger con los nueve pasos declarados desde el principio,
listando como `not implemented yet` los que faltaban en vez de
esconderlos.

Se quitaron dos cosas por especulativas —una tabla `setting` sin usuario
y un `open_in_memory` público— porque escribir el schema completo de una
vez es escribir código sin usuario.

### 10.5 M1 — el edge

**La simplificación que cambió el diseño:** no hace falta escribir el
accept loop a mano. F2 ya termina TLS con resolver dinámico, maneja
upgrades y drena, así que el edge es un `axum::Router` cuyo fallback
despacha por `Host`.

**Un bug real que cazó un test:** las firmas ECDSA son aleatorizadas, así
que reconstruir la CA con `from_ca_cert_pem().self_signed()` **re-firma**
y produce bytes distintos en cada arranque. El fingerprint que el
operador confía habría cambiado en cada reinicio.

### 10.6 M2 — ACME

**El bug del tipo peor, y solo apareció en el nodo real:** probé contra
staging, cambié a producción, reinicié — y el nodo siguió sirviendo el
certificado de staging. Sin error, sin aviso. `issuer.starts_with("acme")`
matcheaba también `acme-staging`. La corrección es guardar la URL del
directorio y comparar exacto. El test de regresión se validó
**reintroduciendo el bug**.

También: los tests de instalación empezaron a pedir certificados de
verdad para un dominio que no es nuestro, contra producción. Ahora
`config_in` pone `acme.disabled = true`, con el porqué al lado.

### 10.7 M4 — cuentas, proyectos y servicios

**Un bug del framework, del tipo silencioso:** con la sesión creada y la
cookie correcta, la consola seguía mandando a `/sign-in`. El macro
`#[view]` le pasaba a `produce` un head *sintético* reconstruido desde la
URI, así que **cualquier middleware sobre una vista veía una petición sin
cabeceras** — y como los middlewares son solo-rechazo, la forma de no
encontrar nada era dejar pasar a todo el mundo. `Parts` implementa
`Clone`; la copia sintética no hacía falta.

Dos cosas que solo aparecieron en el nodo: `install` dejaba corriendo el
binario viejo —el paso `Start` estaba en el ledger— y `install` quemaba
un token de setup todavía válido, o sea convergía rompiendo justo lo que
te acababa de dar.

Del dominio: la contraseña no se recorta —los espacios son parte de ella—;
usuario desconocido y contraseña mala responden igual y pagan el mismo
hash; el env se parte por el *primer* `=`, porque los valores que alguien
pega son URLs de conexión y blobs base64.

### 10.8 M5 — los contenedores corren

**Por qué la red llegó antes de lo planeado:** con el netns del host
compartido, `container_port` no significa nada y `nginx:alpine` choca con
el edge. Un contenedor que hay que modificar para poder desplegarlo no es
una plataforma de despliegue.

Cuatro fallos, los cuatro en el nodo: el ledger por tercera vez (§3);
`project--service` rechazado por containerd (§5.1); `setns: Invalid
argument`, que no nombra ni a systemd ni a la propagación (§3.3); y DNS
que funcionaba para `wget` y no para `nslookup`, porque el host daba
cuatro resolvers y los dos primeros eran IPv6 sobre un bridge IPv4.

### 10.9 M6 — puertos y HTTPS por servicio

Tres fallos, los tres en el nodo: el proxy hablaba HTTP/2 a un contenedor
que solo sabe HTTP/1.1 (`UserUnsupportedVersion`, que no nombra a ninguno
de los dos extremos); `portmap DEL` con lista vacía no borra nada, y el
caso que más necesita limpieza es justo el que la deja vacía; y el puerto
de relleno era `0`, que el plugin rechaza al parsear.

**Límite conocido:** reconciliar solo mira si el contenedor corre, no si
sus mappings coinciden con las filas.

### 10.10 M7 — la consola con marco

Un fallo que solo aparece al cambiar un servicio en caliente: dar un
hostname creaba la ruta y **nadie pedía el certificado**, así que el
nombre quedaba enrutado y sin TLS durante las 12 h que el bucle duerme.
De ahí `Wake` (§4.1). Y la página dice "Certificate on the way" mientras
tanto: se pregunta, no se supone.

### 10.11 M8 — personas y permisos

Ver §5.5, que es donde vive el modelo. Lo que se verificó en el nodo con
una invitación real: el miembro solo ve su proyecto, `second-project`
responde "no such project", `/people` y `/nodes` redirigen, borrar el
proyecto se rechaza por rol, desplegar se permite, y el enlace usado
dice "not valid".

### 10.12 M9 — registry, releases y rollback

Cinco fallos, y ninguno se veía sin el nodo: el índice de etiquetas
compartido con containerd (§6); la referencia de la release sin host, que
containerd leía como un registry a resolver por DNS; desplegar por digest
sin registro local; el push que deja blobs y no snapshots (§6); y
**cambiar una variable movía el servicio de imagen**, porque el
redespliegue usaba la etiqueta del servicio en vez de la release marcada
— justo lo que las releases existen para evitar. Lo mismo al reconciliar.

Además, dos cosas del protocolo: el PUT final de un blob no lleva
`Content-Range`, así que el total hay que preguntárselo a
`Content.Status` o el cliente reintenta cada capa; y una sesión gRPC por
PATCH con trozos de 1 MB, contra los timeouts de TLS.

### 10.13 M10 — el framework publicado y el pipeline

`wabot 0.2.0` en crates.io, así que desaparece el `[patch.crates-io]`.
Eso arregló de paso el CI, que llevaba roto sin que se notara: el patch
apuntaba a una ruta que en un runner no existe, y además faltaba
`protoc`.

La verificación en hardware real cazó un fallo en el propio workflow: la
comprobación de "¿es estático?" buscaba la frase `not a dynamic
executable` y el `ldd` de esa máquina dice `statically linked`. Habría
rechazado exactamente el binario que debía aceptar. Ahora busca
bibliotecas resueltas (`=>`), que es el hecho y no la redacción.

### 10.14 M11 — el dominio como estado

Ver §3.1 y §4.2. La raíz común de las dos correcciones: el nodo tenía
hechos que solo su configuración de arranque podía cambiar. Mover el
dominio a `setting` obligó a repasar cada lector —el arranque del edge,
el bucle de renovación, las rutas, la sugerencia de hostname, la lista de
nodos y `doctor`— y a mudar el último error de ACME, que estaba en la
fila del certificado: justo la que no existe cuando el fallo es "pedí un
nombre y no obtuve nada".

### 10.15 M12 — actualizarse con un clic

Ver §8. Verificado de punta a punta en el nodo: 0.1.0 → 0.1.1 desde la
consola, con `update settled status="done"` escrito por el binario nuevo
leyendo la fila del viejo, la copia de la base en `backups/`, el binario
anterior en `.previous` y los dos contenedores intactos.

### 10.16 M13 — Alpine

Un intento de instalar en Alpine se paró donde tenía que pararse —al
arrancar containerd— y dejó ver que el nodo confundía "systemd" con
"algo que supervisa servicios". Ahora esa pregunta tiene un tipo
(`bootstrap::init::Init`) y tres respuestas, y todo lo que la hacía
—`install`, `doctor`, el preflight, el actualizador— pregunta por lo que
le importa: *¿hay algo que mantenga esto vivo?*

Lo que Alpine enseñó y una distribución con systemd escondía: la
jerarquía de cgroups no se monta sola, `overlay` no se carga solo, y
`Restart=always` no es gratis en OpenRC —hay que pedir
`supervise-daemon`—. Nada de eso es exótico; es lo que systemd venía
haciendo sin que nadie lo escribiera.

Y luego dos que sí eran de Alpine, encontradas desplegando de verdad:
`iptables` no viene en el sistema base —el plugin bridge lo necesita— y
`SystemdCgroup = true` era una constante en un producto que ya sabía
que systemd no siempre está.

Y una tercera, que no era de Alpine en absoluto: **la primera
instalación con dominio no podía funcionar en ninguna máquina**. Pedir
el certificado antes de arrancar el nodo es pedirle a la autoridad que
valide un reto que nadie está sirviendo; como desde 0.1.1 eso era fatal,
el nodo no arrancaba nunca y la siguiente ejecución fallaba igual. En el
nodo Ubuntu no se vio porque el servicio ya llevaba corriendo desde
instalaciones anteriores: la orden se validaba contra el nodo que ya
estaba en marcha. Ver §3.1.

### 10.17 El guardián: los servicios, apartados del nodo

Un nodo murió por falta de memoria, y al mirar por qué apareció algo
peor que la falta de un límite: en node-0 **todos los procesos de los
contenedores tenían `oom_score_adj` -998**, heredado del `-999` de la
unidad de containerd a través del shim, y `wabot-deploy` tenía 0. Ante
una escasez de toda la máquina el kernel elegía la consola —y con ella
el edge y todas las rutas— antes que cualquier contenedor. En la VM con
OpenRC estaban casi empatados (1 frente a 0), que tampoco protege nada.

Los techos por servicio no lo arreglaban: eran opcionales, un servicio
sin techo cuenta como cero en lo prometido, y la suma solo se comprobaba
al guardar un formulario. Nada en el kernel sabía cuánto podían tomar
los servicios *juntos*.

Ahora todo contenedor se crea bajo un padre —`wabot.slice` con systemd,
`/sys/fs/cgroup/wabot` sin él— cuyo `memory.max` es la máquina menos la
reserva de memoria, con swap 0, y cuyo `cpu.max` son los núcleos menos
la reserva de CPU, con peso 10 frente al 100 del nodo. Un OOM ocurre
dentro de ese grupo (`oom_memcg=/wabot.slice` en el log del kernel) y
`memory.oom.group` se lleva el contenedor entero para que `watch`
arranque uno limpio. Cada contenedor tiene además `pids.max` 1024 y
`oom_score_adj` 500, y el nodo baja el suyo a -900 escribiendo en
`/proc/self/oom_score_adj` al arrancar —desde el proceso y no desde la
unidad, porque el actualizador no reescribe la unidad—.

Decidido por Jorge el 2026-11-18: **la memoria nunca se promete por
encima de lo asignable, y la CPU sí**. Una máquina ya no rechaza una
promesa por CPU; la cuota de CPU de una organización sí, porque es un
presupuesto que alguien escribió. Y la reserva de CPU es ahora un tope
duro: los servicios juntos nunca la usan, aunque el nodo esté ocioso.

Dos detalles que solo se vieron en una máquina:

- Con el driver de systemd crun escribe `memory.oom.group` en el cgroup
  `container` de dentro del scope, no en el scope. Es donde viven todos
  los procesos del contenedor, así que el efecto es el mismo.
- `systemctl daemon-reload` no está documentado como algo que reaplique
  los ajustes de cgroup a un slice que ya corre, así que el nodo escribe
  la unidad (lo que vale al arrancar la máquina) **y** hace
  `set-property --runtime` (lo que vale ya). Un drop-in de runtime
  manda sobre el fichero, por eso se reescribe en cada arranque y en
  cada cambio de reserva, nunca se deja viejo.

La ruta del cgroup se fija al crear el contenedor, así que el primer
arranque de una versión con el guardián recrea cada contenedor una vez:
la etiqueta `wabot.guard` nombra al padre y no sus límites, y un
`reconcile` que no la encuentra lo recrea. Las actualizaciones
siguientes no recrean nada. Verificado en las dos familias: en Alpine y
en una VM Debian 13 instalada con la versión anterior y actualizada,
incluido un reinicio de la máquina; un `tail /dev/zero` sin techo murió
dentro del grupo y un fork bomb se quedó en 1024 tareas, con la consola
respondiendo en menos de un segundo en ambos casos.

### 10.18 Ningún servicio sin techo

El guardián protege al nodo, no a los servicios entre sí: uno sin techo
puede llevarse lo que les queda a todos juntos, y la cuenta del nodo lo
contaba como cero. Así que todo servicio nace ahora con un techo de
memoria y uno de CPU —128 MB y medio núcleo en el formulario, visibles
y obligatorios, y los mismos en cualquier nodo, como pidió Jorge: 256 MB
le parecieron demasiado— y ningún formulario deja vaciarlo. Un POST que nunca vio
el formulario recibe lo mismo; un campo vaciado se rechaza, porque es
alguien pidiendo que no haya techo. Crear es una promesa como cualquier
otra: se rechaza si la memoria no cabe en el nodo donde va la primera
copia o en la cuota de la organización, antes de escribir la fila.

Lo que ya existía sin techo de memoria recibe uno al arrancar, antes de
`reconcile` —que, al recrear un contenedor, se lleva su pico—: el
escalón más pequeño que sea al menos una vez y media su `memory.peak`, y
nunca menos de 128 MB, porque un pico leído justo después de reiniciar
no es una medida. Se escribe en el cgroup del propio contenedor, sin
reiniciarlo: es la misma ruta con systemd y con cgroupfs, y es el
fichero donde un techo tiene que acabar de todas formas. Una copia en
otro nodo se mide con lo que ese nodo reportó y recibe el techo con un
despliegue allí.

La CPU de lo existente se deja como estaba. Medio núcleo frenaría casi
del todo un servicio que lleva meses usando ocho, y "todo lo del nodo"
es lo mismo que no tener techo —el guardián ya lo pone— con el único
efecto de inflar la cuota de CPU de una organización. Al guardar la
pestaña de recursos de uno de esos servicios se pide uno.

Lo que ya corre no se rechaza, así que un nodo puede quedar prometido
por encima de lo que tiene. Su página lo dice, con cuánto, y rechaza la
siguiente promesa de memoria hasta que baje un techo, se mueva una
copia o se pare un servicio. node-0 lo estará: 1,87 GB, cuatro servicios sin techo con picos
de 122 a 260 MB.

Verificado en Alpine y en Debian 13 con systemd: el contenedor conservó
su pid y pasó de `max` a su techo; con systemd el techo queda en el cgroup
`container` de dentro del scope, la unidad sigue en `infinity`, un
`daemon-reload` no lo toca y el kernel lo hace cumplir —un `tail
/dev/zero` murió en 255 MB, y con él el contenedor entero, que `watch`
arrancó de nuevo ya con el techo en el scope—.

### 10.19 Lo que no crece no se rechaza, y lo parado no cuenta

0.42.0 salió con la aritmética de admisión contando mal lo que un
servicio ya tenía. `Room.already` era el techo **por copia**, y `fits` lo
restaba multiplicado por las copias de la pregunta, no por las que había.
De ahí salían tres errores con la misma causa:

- **Bajar un techo en un nodo prometido de más se rechazaba.** La suma
  después seguía sin caber, y nadie preguntaba si había crecido. Era
  justo lo que la página del nodo pedía hacer, y node-0 habría quedado
  así al arrancar 0.42.0.
- **El formulario de recursos preguntaba al nodo dueño**, contando una
  copia aunque no hubiera ninguna. Un servicio que solo corría en node-l1
  se juzgaba con la memoria de node-0.
- **Al colocar una copia se descontaba un techo que el nodo nunca había
  contado**, y un nodo al que se pedía pasar de una copia a dos
  descontaba dos. Ambos admitían un techo de más.

Ahora es `Room.held`: lo que las copias del servicio suman de verdad en
ese nodo, calculado con el mismo recorrido que la suma, así que la parte
no puede discrepar del total. Lo que no crece no se rechaza, igual que el
recado ya hacía: se consiente tomar trabajo, nunca soltarlo. Una copia
más (crear, mover, colocar) no descuenta nada. Un techo nuevo se pregunta
a cada nodo que corre copias, con sus medidores si es este y con su
último reporte si es otro, y ese otro vuelve a preguntar con los suyos
cuando le llega.

Y, decidido por Jorge el mismo día, **parar un servicio es llevar sus
réplicas a cero**: ni el nodo ni la organización cuentan su memoria ni su
CPU. Su disco sí, porque sus volúmenes siguen ahí. Arrancarlo otra vez es
una promesa como crearlo, y se admite dentro de `Deployer::deploy`, antes
de cualquier rama que lo ponga en marcha: la del servicio sin imagen y la
del servicio sin copia aquí también lo hacen. Si no cabe, el motivo queda
en la fila y el servicio sigue parado. El precio es que algo que se paró
puede no volver a arrancar si otro ocupó su sitio mientras tanto, y es el
precio honesto: el sitio no estaba guardado.

### 10.20 Los proyectos, apartados por el kernel

Pedido por Jorge el 2026-11-19: cada proyecto, una red que no pueda
hablar con las demás. No lo era. Se midió en node-1 el 2026-08-25 y en la
VM el 2026-10-15: desde el contenedor de una organización respondían el
nginx y el Postgres del operador. `ip_forward=1`, `FORWARD` en `ACCEPT`
sin reglas, y `wabot0` en la misma máquina, así que un contenedor
llegaba también a los puertos que los otros nodos abren en el overlay
para sus copias, y por ellos a contenedores de cualquier proyecto en
cualquier nodo.

Dos cadenas en `filter`, escritas enteras con `iptables-restore
--noflush` y saltadas desde el principio de `FORWARD` e `INPUT`.
`WABOT-PROJECTS` deja pasar lo que va dentro de un bridge y las
respuestas, y tira lo que va de un bridge a otro, de un bridge al
overlay y del overlay a un bridge. `WABOT-PROJECTS-IN` tira lo que un
contenedor manda a una dirección del nodo dentro de `10.42.0.0/16` que
no es de su bridge: el gateway de otro proyecto o la dirección del
overlay son locales, así que esos paquetes van por `INPUT` y una regla
solo de reenvío no los vería.

Tres excepciones, cada una con su motivo:

- **Un puerto publicado es una puerta pública.** Desde otro proyecto se
  entra por la dirección del nodo como desde internet, y la lista que lo
  guarda juzga al contenedor como a cualquiera. Por el gateway de un
  bridge o por la dirección del overlay es la misma DNAT de `portmap`,
  pero ya no es la puerta, sino la entrada de atrás a la copia de otro
  proyecto. Las distingue `--ctorigdst`.
- **Del overlay, solo lo que llegó por un puerto ligado a él**
  (`--ctstate DNAT`): un edge en otro nodo, un standby en otro nodo o el
  dueño que reenvía una base publicada. Nunca la dirección de un
  contenedor.
- **Hacia el overlay, solo un standby que sigue a su primario en otro
  nodo**: desde el bridge de ese proyecto, a ese nodo y a ese puerto, que
  es de una copia de un proyecto y no lleva a ningún otro.

Las cadenas solo tiran: lo que pasa vuelve a `FORWARD` y a lo que la
máquina tenga allí. Eso dejó a los contenedores sin salida en una
máquina cuyo `FORWARD` rechaza por defecto, y es 10.26. Se escriben antes del primer contenedor, antes de
cada uno —para que un proyecto nuevo nunca tenga su primer contenedor en
un bridge que las reglas no conocen— y cada diez segundos, como la
allowlist. Solo con `serve` armado, porque la suite corre como root en
la VM.

En la VM, el 2026-11-19, desde `other.probe`: el contenedor y el
gateway de `pushes` dejaron de responder, y el propio gateway, la
dirección del nodo e internet siguieron respondiendo. Al quitar los
saltos a mano volvió todo lo de octubre, y el bucle los repuso en un
segundo. Lo que cruza el overlay se midió al día siguiente, con las dos
VMs ya unidas (`docs/vm-walk.md` §2.0): desde la copia en `wabot-dev-2`
no se llega ni a la consola del otro nodo por el overlay, ni a su puerto
de overlay, ni a la dirección de overlay del propio nodo, y el edge de
`wabot-dev` sigue repartiendo entre las dos copias. Falta ver a un
standby remoto siguiendo a su primario.

### 10.21 Un nombre de otro nodo, por una suplente

Pedido por Jorge junto con lo anterior: un servicio no llegaba a una base
del mismo proyecto que corría en otro nodo. `/etc/hosts` solo nombraba las
copias de este nodo, y aunque el nombre hubiera resuelto, §10.20 tira lo
que va de un bridge al overlay. Eligió **por nombre**: el servicio escribe
`orders` y llega a donde esté la copia, sin reinicios, sin renumerar y sin
cambiar a quién admite la base.

Un nombre sin copia aquí resuelve a una **suplente** de `10.42.255.0/24`,
un rango que ningún bridge usa. Un `REDIRECT` en `nat PREROUTING -i wd-+`
entrega la conexión a este proceso. `SO_ORIGINAL_DST` dice qué suplente
se pidió, y el bridge por el que entró dice de qué proyecto viene. El nodo
abre entonces la **puerta** del nodo que tiene la copia: un puerto en su
dirección de overlay, atado a `wabot0`. Llama con una línea que nombra el
proyecto, el servicio, la copia y el puerto. La puerta solo deja entrar a
los nodos que el **directorio** del proyecto nombra, y marca a la copia
desde el host. Así la copia ve llegar la conexión desde el gateway de su
propio bridge, que es a quien cada motor ya admite. El directorio lo
deriva el dueño de sus filas y lo manda como errand a cada nodo con una
copia. Un nodo solo lo acepta del dueño, porque es la lista de quién
entra.

Tres decisiones:

- **No los puertos de overlay.** Habrían costado un puerto por cada copia
  de un proyecto repartido, en su siguiente despliegue (un reinicio, para
  una base), y que cada motor aprendiera a admitir el overlay. Una DNAT
  desde el bridge a otro nodo habría puesto los paquetes del contenedor en
  el overlay, que es justo lo que §10.20 cerró. Aquí la segunda conexión
  la hace el nodo.
- **El directorio se recalcula cada diez segundos.** Se deriva de lo que
  llega de otros nodos (dónde está cada copia, qué versión tiene cada
  nodo), que es la forma de casi todos los fallos de red de este
  proyecto. `queue_if_changed` hace gratis la pasada que no cambia nada.
- **Una versión.** Un nodo anterior a 0.44.0 no tiene puerta: sus copias
  no se listan y no se le manda nada. La constante (`DIRECTORY_SINCE`)
  tiene que ser la versión con la que salga esto.

Solo TCP. Una copia aquí siempre gana, y nada pasa a una de otro nodo si
la de aquí muere. Si hay varias fuera se prueban por turno, y una puerta
que no contesta en tres segundos cede a la siguiente. En las VMs, el
2026-11-20: `psql` con `verify-full` desde un contenedor de cada nodo
hasta la base del otro, por su nombre; y desde otro proyecto, nada por
ningún camino. Las tablas están en `docs/network.md`, "A project's names
reach the nodes it runs on".

### 10.22 Dos autoridades con un nombre

Cada nodo firma con su propia autoridad, y todas se llaman `wabot-deploy
local CA`. Un contenedor que otro nodo puso aquí confía en dos desde un
solo fichero (`authorities_for`): la de este nodo y la del dueño. OpenSSL
busca al emisor por nombre y se queda con el primero, así que
`verify-full` fallaba con `SSL error: EVP lib` contra una base firmada por
la segunda. Ninguna prueba conecta a una base con OpenSSL, y en cada
máquina de prueba hay una sola autoridad. Lo encontró la walk de §10.21
en las VMs, y fallaba igual sin suplente: contra una base en el mismo nodo
que el cliente.

El nombre no podía ser lo que cambiara: cada autoridad ya creada conserva
el suyo, y un token de unión la fija. Lo que cambió es la hoja. Ahora
lleva el identificador de la clave que la firmó (`authorityKeyIdentifier`),
que las autoridades ya traían como `subjectKeyIdentifier`, así que OpenSSL
elige por clave. Una hoja guardada sin él se emite de nuevo
(`certs::names_its_issuer`), con la pregunta de siempre: se pregunta por
el certificado, no por la historia. La pasada de certificados se la da al
servidor en marcha en menos de quince minutos, sin reiniciarlo. En las
VMs, el dueño reemitió las dos bases al arrancar y mandó la suya al otro
nodo, y los tres `verify-full` pasaron con el fichero de dos
autoridades.

### 10.23 Lo que nadie corre aquí no se desempaqueta aquí

node-0 llegó a 16 GB usados de 20 el 2026-11-21, y la recolección de
imágenes hacía lo que decía: dos imágenes por servicio. Casi la mitad era
de `nubo-testing`, que corre solo en node-l1. node-0 es su dueño y su
registro, así que guarda sus blobs, que node-l1 descarga cada vez que
arranca una copia. Pero el push también las desempaquetaba: unos 1,6 GB de
snapshots por imagen, porque cada build cambia la primera capa y con ella
todos los chain IDs de encima. La etiqueta `gc.ref.snapshot` del config
mantenía ese árbol mientras existiera la imagen, y el lease de 24 h del
push lo mantenía un día más después de recogida. Eran 4,9 GB que node-0
nunca iba a usar.

Ahora el push no desempaqueta. Lo hace `images::ensure` antes de cada
despliegue, que ya lo hacía porque el del push no era fiable. Y la pasada
de cada hora suelta la etiqueta de toda imagen de un repositorio del que
corre un contenedor normal y que nada aquí usa: ni una copia de un
servicio, ni un contenedor. Los blobs se quedan. Si una copia vuelve, el
despliegue rearma el árbol desde ellos sin descargar nada: en la VM, 0,13 s
para whoami. Tres reglas lo hacen seguro:

- **El árbol es del config, no del registro.** `nubo-testing`, su sidekiq
  y su sidekiq-llm son tres repositorios con un digest. Un config que
  comparte alguna imagen todavía usada aquí se queda con su árbol.
- **Nada suelta un árbol mientras se crea un contenedor.** Entre el
  desempaquetado y `Containers.Create`, la etiqueta es lo único que
  sostiene el árbol. `containers::run` toma un candado de lectura desde
  `ensure` hasta crear el contenedor, y la pasada lo intenta en escritura
  y, si está ocupado, espera a la hora siguiente en vez de frenar un
  despliegue detrás de una descarga.
- **Un repositorio del que no corre ningún contenedor normal no se toca**,
  igual que en la recolección de imágenes. En la VM eso dejó un árbol
  protegido por un repositorio huérfano, `localhost/pushes/whoami`, de
  antes de que el nodo tuviera dominio, con el mismo digest.

El mismo día salió el WAL. Archivar viene encendido y los backups
apagados, y la poda solo sabía medir contra un backup base: sin ninguno
no borraba nada. node-0 tenía 742 MB en los archivos de dos bases
detenidas, que nada podía reproducir sobre ningún backup. Ahora un
archivo que ningún backup conservado ancla guarda lo archivado dentro de
la ventana más un intervalo del calendario, porque el backup que ancla
el principio de la ventana puede haberse enviado a otro sitio, donde esta
pasada no lo ve. Lo de antes se borra, nunca dejando un hueco. Y cada
archivo se mide contra el backup conservado más antiguo que lo nombra, no
solo contra el más antiguo de todos.

### 10.24 Crear es una promesa, lo cree quien lo cree

10.18 dice que crear es una promesa como cualquier otra, y solo era
verdad de un servicio normal. Las dos preguntas —la cuota de la
organización y el sitio en el nodo donde va la primera copia— estaban en
el caso de uso detrás del formulario de servicios y en ningún otro
sitio, así que una base de datos, un store y la copia que deja una
restauración nacían sin que nadie preguntara. En el nodo de la VM, con
2 MB por prometer, se crearon y arrancaron un Valkey de 64 MB, un
PostgreSQL de 128 MB restaurado junto a su original y un store de 256 MB
(2026-12-22). Apareció recorriendo las herramientas de los agentes, y
con un agente llegaba más lejos: quien controla un proyecto prometía la
memoria de todos los demás, y lo que decide entonces qué contenedor
muere es el kernel.

Ahora la pregunta es una, `Deployer::room_to_make`, con el techo con
que nace la cosa. La hace todo lo que crea un servicio: los casos de uso
de un servicio normal y de una base de datos, la orden que crea un
store —que es también la que usa su restauración— y la orden que
restaura una base de datos, antes de buscar el respaldo. Un store
pregunta además por su disco, que la cuota de la organización cuenta
aunque nada lo haga cumplir. La mitad de la cuota es
`quotas::admits_a_new_one`: un servicio que no existe todavía no tiene
nada que descontar, y fabricar uno solo para poder preguntar era lo que
hacía que solo preguntara quien ya lo tenía a mano.

No lo pregunta `wabot-deploy restore`, en la terminal: es de quien
opera la máquina, y la copia que crea arranca con el despliegue que esa
persona lanza después.

El mismo recorrido dejó `volumes/walk-three.web.2` en el disco después
de borrar su proyecto. Una copia que se quita al pedir menos conserva lo
que guardó —`forget_replica` lo dice y es a propósito: nadie confirmó
borrar datos— pero su fila se va, y el borrado del servicio descartaba
solo lo que las filas nombraban. El siguiente servicio con ese nombre que
pidiera una segunda copia habría arrancado sobre los datos de otro.
`discard_storage` lee ahora el disco además de las filas
(`volumes::kept_for`), con `replica::slot_named` como la lectura de
`container_id_for`, hecha preguntándole a ella. La copia de otro nodo
sigue como estaba: ese nodo no sabe distinguir un borrado de un cambio
de sitio, y su directorio se queda.

Los dos arreglos se recorrieron en la VM el 2026-12-23, con 66 MB por
prometer. Un PostgreSQL de 128 MB y un MySQL de 256 MB se rechazaron con
la frase del nodo y no se creó nada; un Valkey de 64 MB se creó; lo
pedido en el otro nodo se rechazó con el nombre de ese nodo. Un store y
las dos restauraciones se rechazaron con el nodo lleno y se crearon al
hacerles sitio. Borrar un servicio que había tenido dos copias se llevó
los dos directorios, lo borrara una persona o un agente.

El recorrido encontró dos cosas más, y las dos eran una frase que la
máquina no respaldaba. La tarjeta de los discos de un servicio decía «se
va con la copia» de cualquier servicio, y eso es de un standby: el
directorio de la segunda copia se quedó, y una segunda copia creada
después arrancó con el fichero de la anterior. La tarjeta dice ahora
cuál de las dos cosas pasa. Y una restauración rechazada en la consola
respondía 404 desde la 0.49.0: la puerta mandaba el rechazo a
`/projects/<proyecto>/restore`, que no es una página, y la prueba que
decía «con el motivo en la página donde se escribió» solo comprobaba
que la dirección llevara un error. Lo encontró el rechazo por sitio, que
es nuevo; los que ya había —un momento que ningún respaldo alcanza, un
nombre ocupado— llevaban ahí desde entonces. Vuelve al formulario, con
el motivo escrito.

### 10.25 Lo que está parado también es de este nodo

El recorrido de 10.24 paró una base de datos para hacer sitio y pulsó
«Back up now». La copia dijo de ella «runs elsewhere, and is that
node's», no la guardó y quedó como buena. `back_up_engine` hacía una
sola pregunta —¿hay aquí una copia con dirección?— y sin ninguna
respondía «no es de este nodo», que es también lo que parece una parada:
parar quita el contenedor y borra la dirección, y la fila se queda. Una
base de datos que alguien paró faltaba en todas las copias hasta que
volviera a arrancar, y la retención iba borrando la última que la tenía.

La distinción que faltaba es la de 10.19 leída al revés: lo parado no
promete memoria, pero sus datos siguen en el disco y siguen siendo de
este nodo. `deploy::taking` pregunta ahora dos cosas. Si una copia de
aquí responde, se le pide con su herramienta, como antes. Si ninguna
responde y el primario está aquí, se copian sus ficheros tal como están:
la herramienta del motor necesita un servidor al que preguntarle, y
arrancar uno para copiarlo sería escribir en una base de datos que
alguien paró. Sin nada corriendo, una copia de ficheros no es una copia
a medio escribir. Se le pregunta a containerd antes y después, y una
base de datos arrancada entretanto pierde su copia y lo dice.

Lo que obligó a tocar la restauración: cada motor sabía leer solo lo
que escribe su herramienta, y habría dicho de una copia que sí tiene la
base de datos que no la tiene. `Engine::backup_files` nombra las dos
formas y la restauración en una copia parte de la que encuentre.

Recorrido en la VM el mismo día con los tres motores: fila escrita,
parada, copia, restauración en una copia, fila leída. Y el recorrido
enseñó otra cosa que no está arreglada: `restore-node`, en una máquina
que ya no tiene el volumen, deja los dos tar de una base de datos que
*estaba en marcha* junto a un directorio vacío, y el motor arranca con
`initdb`. `restore_volumes` dice que el despliegue los desempaqueta y
nadie lo hace. Las restauraciones de nodo que se habían verificado
conservaban sus volúmenes. `docs/databases.md`, «A database that was
stopped was in no backup».

### 10.26 Encender el reenvío no es dejarlo pasar

El 2026-12-25 un nodo real, instalado en una máquina de otra persona,
arrancó sus contenedores y ninguno llegaba a nada: respondían su puerta
de enlace y la dirección del nodo, y todo lo de más allá —el router, un
DNS, internet— se quedaba esperando. Al revés igual: el edge de otro
nodo respondía 502 a un servicio que había arrancado bien.

El nodo enciende `ip_forward` al instalarse y no escribía ninguna regla
que deje pasar nada por `FORWARD`. 10.20 lo dice como una virtud, «las
cadenas solo tiran», y lo es para lo que esas cadenas hacen; pero dejaba
el paso a la política de la cadena, y la política era `ACCEPT` en todas
las máquinas donde esto se había probado. Docker la pone en `DROP`
cuando es él quien enciende el reenvío, y ufw siempre. 3.2 admite un
containerd que instaló Docker, así que era un caso admitido que nadie
había corrido. Reproducido en las dos VM con
`iptables -P FORWARD DROP`: los mismos síntomas, en las dos direcciones.

`infra::passage` escribe dos cadenas, en la misma transacción que las de
10.20. `WABOT-FORWARD` deja pasar lo que sale de un bridge, las
respuestas que vuelven a uno y lo que un puerto publicado mandó a un
contenedor, que es la única manera de que algo nuevo llegue a uno: el
DNAT de `portmap`, desde internet o desde otro nodo por el overlay.
`WABOT-INPUT` salió del recorrido y no del reporte: con ufw, que rechaza
también en `INPUT`, una base de datos de otro nodo dejó de responder por
su nombre, porque el nombre se redirige al propio nodo y el otro nodo
entra por la puerta del overlay. Deja entrar los puertos del nodo —los
tres a los que él mismo redirige a un contenedor, y la puerta y su API
desde el overlay— y ninguno más: SSH desde el overlay sigue siendo lo
que diga la máquina.

Tres decisiones, cada una con su razón:

- **Al final de la cadena, no al principio.** Las reglas de quien opera
  la máquina se leen antes, y esto solo suple la política. Docker y el
  plugin `firewall` de CNI se ponen arriba y ofrecen una cadena aparte
  para el operador; aquí el operador no tiene que saber que existe.
- **Cada cadena pregunta primero a las de 10.20.** Así no deja pasar
  nada que aquellas tiren, sea cual sea el orden en que queden los
  saltos.
- **Justo antes de la primera regla que lo rechaza todo.** Hay máquinas
  que cierran con una regla final en vez de una política, y después de
  esa regla no se lee nada. El salto se coloca delante y se recoloca
  cada diez segundos: una regla que alguien añade después vuelve a
  leerse antes.

Lo que una cadena «cierra» se decide leyendo `iptables -S`, y el
recorrido corrigió el criterio dos veces. La cadena `ufw-not-local`
termina en un `DROP` de todo y no cierra nada, porque antes devuelve lo
que va a esta máquina; leída como cierre, el salto quedó delante de
todas las reglas de ufw. Y `doctor` llamó cortados a contenedores que
salían a internet, porque ufw pone también en `DROP` la tabla de IPv6,
que a un contenedor no le concierne.

Lo que no puede arreglar lo dice `doctor`: un paquete pasa por todas las
tablas enganchadas, y un `ACCEPT` en una no contesta a un `DROP` en
otra. firewalld tiene la suya, y una máquina puede llevar reglas en los
dos backends de iptables. Y `ip_forward` se vuelve a encender cada diez
segundos si algo lo apaga, que antes solo se miraba al instalar.

Recorrido en las dos VM, con la política en `DROP`, con Docker, con ufw
y tras reiniciar: salida a internet, DNS, el edge de un nodo a una copia
en el otro, un puerto publicado, una base de datos y un servicio de otro
nodo por su nombre, dos proyectos que siguen sin verse y la lista de
destinos de un proyecto, que sigue mandando. Un nodo en 0.49.0 con el
fallo quedó bien solo con cambiarle el binario. No corrido: firewalld,
una máquina con los dos backends, y un standby siguiendo a su primario
en otro nodo.

