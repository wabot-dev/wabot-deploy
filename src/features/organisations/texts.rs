//! What the organisations pages say.
//!
//! Sorted by the English, which is what makes a duplicate or a stray
//! entry something `cargo test` finds rather than something a reader
//! has to.

pub(crate) const TABLE: &[(&str, &str)] = &[
    (" person/people", " persona(s)"),
    (" project(s)", " proyecto(s)"),
    ("An organisation has its own projects, people and console on this node.", "Una organización tiene sus propios proyectos, personas y consola en este nodo."),
    ("Answers for it", "Responde por ella"),
    ("Console", "Consola"),
    ("Create organisation", "Crear organización"),
    ("Delete organisation and everything in it", "Eliminar la organización y todo lo que contiene"),
    ("Deletes its projects, their services and data, and its people, on every node.", "Borra sus proyectos, con sus servicios y datos, y sus personas, en todos los nodos."),
    ("For its console and its services' names. It has to point at this node. Empty turns its console off.", "Para su consola y los nombres de sus servicios. Tiene que apuntar a este nodo. Vacío apaga su consola."),
    ("For its console. Its services have their own lists.", "Para su consola. Sus servicios tienen sus propias listas."),
    ("Give it one in Settings, to administer it from.", "Dale uno en Ajustes, para administrarla desde ahí."),
    ("Invite an administrator", "Invitar a un administrador"),
    ("It has no domain yet, so the link is on this node's name.", "Aún no tiene dominio, así que el enlace está en el nombre de este nodo."),
    ("It has no domain, so it has no console yet.", "No tiene dominio, así que todavía no tiene consola."),
    ("Its administrators.", "Sus administradores."),
    ("Its projects, people and console are its own.", "Sus proyectos, su gente y su consola son suyos."),
    ("Memory like 2 GB, CPU like 0.5 or 500m. Summed over every copy, on every node.", "Memoria como 2 GB, CPU como 0.5 o 500m. Se suma entre todas las copias, en todos los nodos."),
    ("No domain", "Sin dominio"),
    ("Nobody administers this organisation, so nothing in it can be changed.", "Nadie administra esta organización, así que nada en ella se puede cambiar."),
    ("Nobody, so nothing in it can be changed. Invite an administrator in Settings.", "Nadie, así que nada en ella se puede cambiar. Invita a un administrador en Ajustes."),
    ("None yet. Its administrator makes the first one.", "Todavía ninguno. Su administrador crea el primero."),
    ("Quota", "Cuota"),
    ("Slug", "Slug"),
    ("Summed over every copy, on every node.", "Se suma entre todas las copias, en todos los nodos."),
    ("The link works once, within seven days.", "El enlace sirve una vez, durante siete días."),
    ("This node is not shared out to anybody yet.", "Este nodo todavía no se reparte con nadie."),
    ("What it has taken", "Lo que ha tomado"),
    ("Where its people sign in, and the suffix its service names hang off.", "Dónde entra su gente, y el sufijo del que cuelgan los nombres de sus servicios."),
    ("Who this node is shared out to.", "Entre quiénes se reparte este nodo."),
];

pub fn t(english: &'static str) -> &'static str {
    crate::shell::texts::language::translated(english, TABLE)
}
