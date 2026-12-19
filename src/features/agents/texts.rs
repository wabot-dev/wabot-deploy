//! Agents: connecting one, what a project lets them hold and what a
//! person granted.
//!
//! Sorted by the English, which is what makes a duplicate or a stray
//! entry something `cargo test` finds rather than something a reader
//! has to.

pub(crate) const TABLE: &[(&str, &str)] = &[
    (" as you", " en tu nombre"),
    ("1 hour", "1 hora"),
    ("24 hours", "24 horas"),
    ("7 days", "7 días"),
    ("8 hours", "8 horas"),
    ("An agent asks to connect", "Un agente pide conectarse"),
    ("Approve", "Aprobar"),
    ("Connect", "Conectar"),
    ("Connecting gives it nothing on any project. It asks for each, and you answer here.", "Conectarlo no le da nada en ningún proyecto. Pide cada uno, y tú respondes aquí."),
    ("Control — deploys and changes services", "Control — despliega y cambia servicios"),
    ("Give it", "Darle"),
    ("It says: ", "Dice: "),
    ("Its name is its own word. Where it sends you back is not: check it.", "El nombre lo dice él. A dónde te devuelve, no: compruébalo."),
    ("No agent is asking to connect. Start again from the agent.", "Ningún agente pide conectarse. Empieza de nuevo desde el agente."),
    ("No agent is asking. A request waits five minutes.", "Ningún agente pide nada. Una petición espera cinco minutos."),
    ("Queries — reads, and changes nothing", "Consultas — lee, y no cambia nada"),
    ("Refuse", "Rechazar"),
    ("The agent shows this code in its chat. A request with a code you never saw there is not yours: refuse it.", "El agente muestra este código en su chat. Una petición con un código que nunca viste allí no es tuya: recházala."),
    ("This project is closed to agents, so there is nothing to give.", "Este proyecto está cerrado a los agentes, así que no hay nada que dar."),
    ("asks for ", "pide "),
    ("sends you back to ", "te devuelve a "),
    ("to call ", "para llamar a "),
];

pub fn t(english: &'static str) -> &'static str {
    crate::shell::texts::language::translated(english, TABLE)
}
