//! What this machine's own settings say — its domain, its reserves,
//! what it will do for anybody — and what the node says needs somebody.
//!
//! Sorted by the English, which is what makes a duplicate or a stray
//! entry something `cargo test` finds rather than something a reader
//! has to.

pub(crate) const TABLE: &[(&str, &str)] = &[
    ("A backup did not work", "Un backup no funcionó"),
    (
        "A certificate would not issue",
        "Un certificado no se pudo emitir",
    ),
    ("A copy will not start", "Una copia no arranca"),
    (
        "A database is not archiving its log",
        "Una base no está archivando su log",
    ),
    (
        "A node this one cannot reach",
        "Un nodo que este no alcanza",
    ),
    (
        "A tunnel that stopped working",
        "Un túnel que dejó de funcionar",
    ),
    ("An agent holds nothing until a person grants it, one project at a time, and every project is closed to agents until an owner opens it.", "Un agente no tiene nada hasta que una persona se lo concede, proyecto a proyecto, y todo proyecto está cerrado a los agentes hasta que un propietario lo abre."),
    (
        "An instruction was refused",
        "Una instrucción fue rechazada",
    ),
    ("Answer agents over MCP, at /mcp on every console", "Atender agentes por MCP, en /mcp de cada consola"),
    ("Capabilities", "Capacidades"),
    ("Copies out of the rotation", "Copias fuera de la rotación"),
    ("DNS server", "Servidor DNS"),
    ("Empty closes SSH. Locked out? On the machine's own terminal:", "Vacío cierra SSH. ¿Te quedaste fuera? En la terminal de la propia máquina:"),
    (
        "Every copy of a database on one machine",
        "Todas las copias de una base en una máquina",
    ),
    ("Images kept", "Imágenes que se guardan"),
    ("It has to include the address you are on now. The network's nodes always get in.", "Tiene que incluir la dirección desde la que estás. Los nodos de la red siempre entran."),
    ("Its port, as sshd reports it: ", "Su puerto, según sshd: "),
    ("Let Anthropic's addresses reach it, for claude.ai", "Dejar pasar las direcciones de Anthropic, para claude.ai"),
    ("No way to reach a node", "Sin camino hacia un nodo"),
    ("Nothing does.", "Nada."),
    ("Only needed when a console's allowlist is closed: claude.ai calls from Anthropic, not from you. Every customer of theirs shares those addresses, so the token still decides.", "Solo hace falta si la lista de una consola está cerrada: claude.ai llama desde Anthropic, no desde ti. Todos sus clientes comparten esas direcciones, así que sigue decidiendo el token."),
    ("Per service", "Por servicio"),
    ("Pushes and pulls. The network's nodes can always pull what they run.", "Push y pull. Los nodos de la red siempre pueden bajar lo que ejecutan."),
    ("Run stores of buckets, which speak S3", "Correr almacenes de buckets, que hablan S3"),
    ("Runs Garage, under the GNU AGPLv3. Turned off, running stores keep running but none can be started or created.", "Usa Garage, bajo la GNU AGPLv3. Apagado, los almacenes en marcha siguen, pero no se puede arrancar ni crear ninguno."),
    ("SSH", "SSH"),
    ("Storage nothing claims", "Almacenamiento que nadie reclama"),
    ("The disk is freed a day after the push.", "El disco se libera un día después del push."),
    ("The disk is nearly full", "El disco está casi lleno"),
    ("The registry under this node's name", "El registry bajo el nombre de este nodo"),
    ("The running and the newest image always stay. Empty is two.", "La imagen en marcha y la más nueva siempre se quedan. Vacío es dos."),
    ("This console", "Esta consola"),
    (
        "Two nodes claim one address",
        "Dos nodos reclaman una dirección",
    ),
];

pub fn t(english: &'static str) -> &'static str {
    crate::shell::texts::language::translated(english, TABLE)
}

pub fn word(text: &str) -> &str {
    crate::shell::texts::language::word_in(text, TABLE)
}
