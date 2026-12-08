//! What the page that shows a secret once says.
//!
//! Sorted by the English, which is what makes a duplicate or a stray
//! entry something `cargo test` finds rather than something a reader
//! has to.

pub(crate) const TABLE: &[(&str, &str)] = &[
    ("Give this to the client", "Dale esto al cliente"),
    (
        "It is the password for docker login.",
        "Es la contraseña para docker login.",
    ),
    (
        "It works once, within 24 hours, on a machine with wabot-deploy installed.",
        "Sirve una vez, durante 24 horas, en una máquina con wabot-deploy instalado.",
    ),
    (
        "It works once, within fifteen minutes.",
        "Sirve una vez, durante quince minutos.",
    ),
    (
        "It works once, within seven days.",
        "Sirve una vez, durante siete días.",
    ),
    ("Log in with this", "Entra con esto"),
    (
        "On the other node's console: Nodes, Join a network. Or on its terminal:",
        "En la consola del otro nodo: Nodos, Unirse a una red. O en su terminal:",
    ),
    (
        "Paste this into the other node",
        "Pega esto en el otro nodo",
    ),
    (
        "S3 clients read these variables. The key opens only this bucket.",
        "Los clientes S3 leen estas variables. La clave abre solo este bucket.",
    ),
    ("Send this link", "Envía este enlace"),
    ("Shown once", "Se muestra una vez"),
    (
        "Shown only this once. Copy it now.",
        "Solo se muestra esta vez. Cópialo ahora.",
    ),
];
