//! What the updates pages say.
//!
//! Sorted by the English, which is what makes a duplicate or a stray
//! entry something `cargo test` finds rather than something a reader
//! has to.

pub(crate) const TABLE: &[(&str, &str)] = &[
    (" is available.", " está disponible."),
    (
        " is published, with no build for this machine.",
        " está publicada, sin compilación para esta máquina.",
    ),
    (" · pre-release", " · versión previa"),
    (" · published ", " · publicada "),
    ("Check again", "Comprobar de nuevo"),
    (
        "Could not read the release list: ",
        "No se pudo leer la lista de versiones: ",
    ),
    ("Earlier attempts", "Intentos anteriores"),
    ("Finished", "Terminada"),
    ("Install", "Instalar"),
    ("Install this release", "Instalar esta versión"),
    ("Installed", "Instalada"),
    ("Installing", "Instalando"),
    (
        "Installing one restarts the node; the containers keep running.",
        "Instalar una reinicia el nodo; los contenedores siguen en marcha.",
    ),
    ("Last update", "Última actualización"),
    ("No build here", "Sin binario aquí"),
    ("Read it on GitHub", "Leerlo en GitHub"),
    (
        "The node restarts on its own, and this page follows along.",
        "El nodo se reinicia solo, y esta página lo sigue.",
    ),
    (
        "This build is newer than any release published.",
        "Esta compilación es más nueva que cualquier versión publicada.",
    ),
    (
        "This is the newest release published.",
        "Esta es la versión más nueva publicada.",
    ),
    (
        "This release came with no notes.",
        "Esta versión vino sin notas.",
    ),
    ("What is in it", "Qué lleva"),
    ("newer than what is running", "más nueva que la que corre"),
    (
        "no build for this machine",
        "no hay binario para esta máquina",
    ),
    ("older than what is running", "más vieja que la que corre"),
];

pub fn t(english: &'static str) -> &'static str {
    crate::shell::texts::language::translated(english, TABLE)
}
