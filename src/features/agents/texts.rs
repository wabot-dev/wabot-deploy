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
    ("An administrator's agent may also change them, and that reaches everything that runs here. A project closed to agents is still not entered, and what makes a way in is done here.", "El agente de un administrador también puede cambiarlos, y eso alcanza a todo lo que corre aquí. A un proyecto cerrado a los agentes sigue sin entrar, y lo que crea una forma de entrar se hace aquí."),
    ("An administrator's agent may read it: nodes, settings, organisations, people.", "El agente de un administrador puede leerlo: nodos, ajustes, organizaciones, personas."),
    ("An agent asks to connect", "Un agente pide conectarse"),
    ("Approve", "Aprobar"),
    ("Connect", "Conectar"),
    ("Connecting gives it nothing on any project. It asks for each, and you answer here.", "Conectarlo no le da nada en ningún proyecto. Pide cada uno, y tú respondes aquí."),
    ("Control — changes the machine, its network and its organisations", "Control — cambia la máquina, su red y sus organizaciones"),
    ("Control — changes what the project holds, and may delete it", "Control — cambia lo que tiene el proyecto, y puede borrarlo"),
    ("Control — deploys and changes what the project holds", "Control — despliega y cambia lo que tiene el proyecto"),
    ("Give it", "Darle"),
    ("It says: ", "Dice: "),
    ("Its name is its own word. Where it sends you back is not: check it.", "El nombre lo dice él. A dónde te devuelve, no: compruébalo."),
    ("No agent can ask for the node itself, whoever approves.", "Ningún agente puede pedir el nodo en sí, lo apruebe quien lo apruebe."),
    ("No agent is asking to connect. Start again from the agent.", "Ningún agente pide conectarse. Empieza de nuevo desde el agente."),
    ("No agent is asking. A request waits five minutes.", "Ningún agente pide nada. Una petición espera cinco minutos."),
    ("Queries — reads, and changes nothing", "Consultas — lee, y no cambia nada"),
    ("Refuse", "Rechazar"),
    ("The agent shows this code in its chat. A request with a code you never saw there is not yours: refuse it.", "El agente muestra este código en su chat. Una petición con un código que nunca viste allí no es tuya: recházala."),
    ("This node is closed to agents, so there is nothing to give.", "Este nodo está cerrado a los agentes, así que no hay nada que dar."),
    ("This project is closed to agents, so there is nothing to give.", "Este proyecto está cerrado a los agentes, así que no hay nada que dar."),
    ("What an agent may hold on this node", "Lo que un agente puede tener en este nodo"),
    ("asks for ", "pide "),
    ("sends you back to ", "te devuelve a "),
    ("to call ", "para llamar a "),
];

pub fn t(english: &'static str) -> &'static str {
    crate::shell::texts::language::translated(english, TABLE)
}
