//! What the Backup tab says: where a copy goes and when, how long it is
//! kept, the bucket's credential, and how the last one went.
//!
//! Sorted by the English, which is what makes a duplicate or a stray
//! entry something `cargo test` finds rather than something a reader
//! has to.

pub(crate) const TABLE: &[(&str, &str)] = &[
    (" copied while running", " copiados mientras corrían"),
    (" volume(s)", " volumen(es)"),
    (". Backups do not include them.", ". Los backups no las incluyen."),
    ("A directory here, ssh://[user@]host/path or s3://bucket/prefix. Empty keeps them on this machine.", "Un directorio aquí, ssh://[usuario@]host/ruta o s3://bucket/prefijo. Vacío los deja en esta máquina."),
    ("Access key id", "Access key id"),
    ("At (UTC)", "A las (UTC)"),
    ("Back up now", "Hacer un backup ahora"),
    ("Backing up this node", "Backup de este nodo"),
    ("Backing up…", "Haciendo el backup…"),
    ("Bucket credentials", "Credenciales del bucket"),
    ("Day", "Día"),
    ("Empty for Amazon.", "Vacío para Amazon."),
    ("Empty keeps the stored one.", "Vacío conserva la guardada."),
    ("Every day", "Cada día"),
    ("Every week", "Cada semana"),
    ("Forget them", "Olvidarlas"),
    ("Friday", "Viernes"),
    ("How often", "Cada cuánto"),
    ("In use: the backups go to a bucket.", "En uso: los backups van a un bucket."),
    ("It held", "Contenía"),
    ("It is not tried again until the next one, or Back up now.", "No se vuelve a intentar hasta el siguiente, o con «Hacer un backup ahora»."),
    ("Keep the write-ahead log", "Guardar el log de escritura anticipada"),
    ("Kept for (days)", "Se guardan (días)"),
    ("Kept in ", "Se guardan en "),
    ("Last attempt", "Último intento"),
    ("Last good one", "Último que funcionó"),
    ("Monday", "Lunes"),
    ("Never — I take them myself", "Nunca — los hago yo"),
    ("Next", "Siguiente"),
    ("None on this machine.", "Ninguno en esta máquina."),
    ("Saturday", "Sábado"),
    ("Secret access key", "Secret access key"),
    ("Showing the newest ", "Mostrando los más nuevos: "),
    ("Sunday", "Domingo"),
    ("The last attempt did not work: ", "El último intento no funcionó: "),
    ("Thursday", "Jueves"),
    ("Tuesday", "Martes"),
    ("Wednesday", "Miércoles"),
    ("Where the copy goes", "Dónde va la copia"),
    ("a node with no id", "un nodo sin id"),
    ("never from here", "nunca desde aquí"),
    ("none on this node", "ninguna en este nodo"),
    ("nothing is scheduled", "no hay nada programado"),
    ("running now", "en marcha ahora"),
];

pub fn t(english: &'static str) -> &'static str {
    crate::shell::texts::language::translated(english, TABLE)
}
