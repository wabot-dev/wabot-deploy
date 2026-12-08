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
    ("A client needs the endpoint and the region:", "Un cliente necesita el endpoint y la región:"),
    ("A new store beside this one, without its keys and with no public bucket.", "Un almacén nuevo junto a éste, sin sus claves y sin ningún bucket público."),
    ("A second, read-only address for the same objects. It has to point at this node.", "Una segunda dirección, de solo lectura, para los mismos objetos. Tiene que apuntar a este nodo."),
    ("Abandon unfinished uploads after, in days", "Abandonar subidas sin terminar tras, en días"),
    ("All buckets", "Todos los buckets"),
    ("Also at a name of your own", "También en un nombre propio"),
    ("And at", "Y en"),
    ("Anyone can read its objects, but not list them. A path ending in / answers its index.html.", "Cualquiera puede leer sus objetos, pero no listarlos. Una ruta que acaba en / responde su index.html."),
    ("Buckets are off on this node. An administrator turns them on, under Capabilities.", "Los buckets están apagados en este nodo. Un administrador los enciende, en Capacidades."),
    ("Create bucket", "Crear bucket"),
    ("Create key", "Crear clave"),
    ("Delete bucket", "Borrar bucket"),
    ("Delete objects after, in days", "Borrar objetos tras, en días"),
    ("Each bucket", "Cada bucket"),
    ("Each bucket is a name under it: point *.<domain> here too. Cannot be changed later.", "Cada bucket es un nombre bajo él: apunta también *.<dominio> aquí. No se puede cambiar después."),
    ("Empty is never. Checked once a day, at midnight UTC.", "Vacío es nunca. Se revisa una vez al día, a medianoche UTC."),
    ("How to reach it", "Cómo llegar a él"),
    ("It may", "Puede"),
    ("Keys", "Claves"),
    ("Left on this store's disk: ", "Queda en el disco de este almacén: "),
    ("Make private", "Hacer privado"),
    ("Make public", "Hacer público"),
    ("None. A key opens only this bucket.", "Ninguna. Una clave abre solo este bucket."),
    ("Only an empty bucket can be deleted. Its keys go with it.", "Solo se puede borrar un bucket vacío. Sus claves se van con él."),
    ("Only signature version 4 is accepted, for this region.", "Solo se acepta la firma versión 4, para esta región."),
    ("Pages that may reach it from a browser", "Páginas que pueden llegar a él desde un navegador"),
    ("Pages that use it from a browser, one per line: https://app.example.com, https://*.example.com or *.", "Páginas que lo usan desde un navegador, una por línea: https://app.example.com, https://*.example.com o *."),
    ("Private: every request is signed with one of its keys.", "Privado: cada petición va firmada con una de sus claves."),
    ("Promised: ", "Prometido: "),
    ("Public read", "Lectura pública"),
    ("Read at", "Se lee en"),
    ("Reads and writes", "Lee y escribe"),
    ("Reads only", "Sólo lee"),
    ("Rules", "Reglas"),
    ("That address has to point where the store's does. One record covers every bucket: ", "Esa dirección tiene que apuntar a donde apunta la del almacén. Un registro cubre todos los buckets: "),
    ("The store is not running, so what it holds cannot be asked.", "El almacén no está corriendo, así que no se puede preguntar qué guarda."),
    ("The store is not running: sizes are unknown and keys cannot be created.", "El almacén no está en marcha: no se saben los tamaños ni se pueden crear claves."),
    ("Unfinished uploads", "Subidas sin terminar"),
    ("What each bucket holds is what ", "Lo que guarda cada bucket es lo que "),
    ("What it holds is what ", "Lo que guarda es lo que "),
    ("What it is for", "Para qué es"),
    ("What its buckets may hold together.", "Lo que pueden guardar sus buckets entre todos."),
    ("Whatever uses it stops reaching the bucket. It cannot be undone.", "Lo que la usa deja de alcanzar el bucket. No se puede deshacer."),
    ("Without requestChecksumCalculation, the JavaScript SDK's presigned uploads are refused.", "Sin requestChecksumCalculation, las subidas prefirmadas del SDK de JavaScript se rechazan."),
    ("Writes past it are refused. Together, buckets have to fit the store's disk.", "Las escrituras que lo pasen se rechazan. Juntos, los buckets tienen que caber en el disco del almacén."),
    ("up to ", "hasta "),
];

pub fn t(english: &'static str) -> &'static str {
    crate::shell::texts::language::translated(english, TABLE)
}
