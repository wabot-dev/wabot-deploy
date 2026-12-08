//! What a store of buckets' pages say.
//!
//! Sorted by the English, which is what makes a duplicate or a stray
//! entry something `cargo test` finds rather than something a reader
//! has to.

pub(crate) const TABLE: &[(&str, &str)] = &[
    (" has not reported what each bucket holds yet.", " todavía no ha informado lo que guarda cada bucket."),
    (" has not reported what it holds yet.", " todavía no ha informado lo que guarda."),
    (" last reported.", " informó por última vez."),
    (" objects", " objetos"),
    ("A bucket is deleted only when it is empty, and its keys stop working with it. Emptying one is a client's job: the store refuses while anything is in it.", "Un bucket sólo se borra cuando está vacío, y sus claves dejan de funcionar con él. Vaciarlo es trabajo de un cliente: el almacén se niega mientras quede algo dentro."),
    ("A client given the endpoint reaches a bucket either at its own name or as the first part of the path, whichever it builds — aws and boto3 build the path, the JavaScript SDK the name — and both work. It needs the endpoint and the region and nothing else:", "Un cliente con el endpoint llega a un bucket en su propio nombre o como primera parte de la ruta, según lo que construya —aws y boto3 construyen la ruta, el SDK de JavaScript el nombre—, y las dos funcionan. Necesita el endpoint y la región, y nada más:"),
    ("A new store beside this one, with its buckets and none of its keys. No bucket of the copy is public.", "Un almacén nuevo junto a éste, con sus buckets y ninguna de sus claves. Ningún bucket de la copia es público."),
    ("A write that would take it past this is refused with an error the client reads. The store's buckets together have to fit its disk.", "Una escritura que lo pasaría de aquí se rechaza con un error que el cliente lee. Los buckets del almacén juntos tienen que caber en su disco."),
    ("Abandon unfinished uploads after, in days", "Abandonar subidas sin terminar tras, en días"),
    ("All buckets", "Todos los buckets"),
    ("Also at a name of your own", "También en un nombre propio"),
    ("And at", "Y en"),
    ("Anyone reads an object by its key at the bucket's own address, with no key of their own, as on Amazon: a request that is signed is still the API's. It does not list what the bucket holds, and a path that ends in / answers its index.html.", "Cualquiera lee un objeto por su clave en la dirección del bucket, sin una clave de acceso propia, como en Amazon: una petición firmada sigue yendo al API. No lista lo que guarda el bucket, y una ruta que termina en / responde su index.html."),
    ("Create bucket", "Crear bucket"),
    ("Create key", "Crear clave"),
    ("Delete bucket", "Borrar bucket"),
    ("Delete objects after, in days", "Borrar objetos tras, en días"),
    ("Each bucket", "Cada bucket"),
    ("Each bucket is a name under it: point *.<domain> here too. Cannot be changed later.", "Cada bucket es un nombre bajo él: apunta también *.<dominio> aquí. No se puede cambiar después."),
    ("Empty is never. An upload in parts that nobody finished holds disk and appears in no listing. The store looks once a day, at midnight UTC, so an object goes within a day of its time, not at it.", "Vacío es nunca. Una subida por partes que nadie terminó ocupa disco y no aparece en ningún listado. El almacén mira una vez al día, a medianoche UTC, así que un objeto se va dentro del día de su plazo, no en el momento exacto."),
    ("How to reach it", "Cómo llegar a él"),
    ("It may", "Puede"),
    ("Keys", "Claves"),
    ("Left on this store's disk: ", "Queda en el disco de este almacén: "),
    ("Make private", "Hacer privado"),
    ("Make public", "Hacer público"),
    ("None yet. A bucket holds objects under keys, and is reached with a key of its own.", "Ninguno todavía. Un bucket guarda objetos bajo claves, y se llega a él con una clave propia."),
    ("None. A key opens this bucket and no other, and its secret is shown once, when it is made.", "Ninguna. Una clave abre este bucket y ningún otro, y su secreto se muestra una vez, cuando se crea."),
    ("One origin per line, like https://app.example.com; https://*.example.com for every name under it, or * for any page at all. Without one, an upload from a browser fails there and works in curl.", "Un origen por línea, como https://app.example.com; https://*.example.com para cada nombre bajo él, o * para cualquier página. Sin ninguno, una subida desde un navegador falla allí y funciona con curl."),
    ("Optional. A public bucket is read at its own address already; this is a second name for the same objects, the way a CDN's name is put in front of a bucket. It serves objects and nothing else — no S3 client reaches the bucket there — it has to point at this node, and the store's allowlist applies to it.", "Opcional. Un bucket público ya se lee en su propia dirección; esto es un segundo nombre para los mismos objetos, como el nombre de una CDN delante de un bucket. Sirve objetos y nada más —ningún cliente S3 llega al bucket ahí—, tiene que apuntar a este nodo, y la lista de acceso del almacén se le aplica."),
    ("Pages that may reach it from a browser", "Páginas que pueden llegar a él desde un navegador"),
    ("Private: every request is signed with one of its keys.", "Privado: cada petición va firmada con una de sus claves."),
    ("Promised: ", "Prometido: "),
    ("Public read", "Lectura pública"),
    ("Read at", "Se lee en"),
    ("Reads and writes", "Lee y escribe"),
    ("Reads only", "Sólo lee"),
    ("Requests are signed with signature version 4 only. One signed the old way, version 2, is refused with Amazon's own answer: The authorization mechanism you have provided is not supported. boto3 presigns that way only in Amazon's oldest regions, us-east-1 among them; told this region, it signs with version 4 by itself. A request signed for another region is answered with this one: aws and boto3 sign it again by themselves, and any other client, or a presigned URL, is refused.", "Las peticiones se firman sólo con la versión 4 de la firma. Una firmada a la antigua, con la versión 2, se rechaza con la respuesta del propio Amazon: The authorization mechanism you have provided is not supported. boto3 prefirma así sólo en las regiones más antiguas de Amazon, entre ellas us-east-1; con esta región firma con la versión 4 por sí solo. Una petición firmada para otra región recibe esta como respuesta: aws y boto3 la vuelven a firmar por sí solos, y cualquier otro cliente, o una URL prefirmada, se rechaza."),
    ("Rules", "Reglas"),
    ("That address has to point where the store's does. One record covers every bucket: ", "Esa dirección tiene que apuntar a donde apunta la del almacén. Un registro cubre todos los buckets: "),
    ("The JavaScript SDK puts the checksum of an empty body into a presigned upload, so anything uploaded to it is refused as not matching. requestChecksumCalculation above is what stops it.", "El SDK de JavaScript mete la suma de comprobación de un cuerpo vacío en una subida prefirmada, así que todo lo que se sube con ella se rechaza por no coincidir. requestChecksumCalculation, arriba, es lo que lo evita."),
    ("The store is not running, so what each bucket holds cannot be asked, and keys cannot be made.", "El almacén no está corriendo, así que no se puede preguntar qué guarda cada bucket, ni crear claves."),
    ("The store is not running, so what it holds cannot be asked.", "El almacén no está corriendo, así que no se puede preguntar qué guarda."),
    ("This node runs no stores of buckets. An administrator turns them on in the node's settings, under Capabilities.", "Este nodo no corre almacenes de buckets. Un administrador los activa en los ajustes del nodo, en Capacidades."),
    ("Unfinished uploads", "Subidas sin terminar"),
    ("What each bucket holds is what ", "Lo que guarda cada bucket es lo que "),
    ("What it holds is what ", "Lo que guarda es lo que "),
    ("What it is for", "Para qué es"),
    ("What its buckets may hold together.", "Lo que pueden guardar sus buckets entre todos."),
    ("Whatever uses it stops reaching the bucket. It cannot be undone.", "Lo que la usa deja de alcanzar el bucket. No se puede deshacer."),
    ("up to ", "hasta "),
];

pub fn t(english: &'static str) -> &'static str {
    crate::shell::texts::language::translated(english, TABLE)
}
