//! What the two people pages say — the machine's own and an
//! organisation's — and the page a stranger opens to accept an
//! invitation.
//!
//! Sorted by the English, which is what makes a duplicate or a stray
//! entry something `cargo test` finds rather than something a reader
//! has to.

pub(crate) const TABLE: &[(&str, &str)] = &[
    ("Accounts", "Cuentas"),
    ("Administrator — everything", "Administrador — todo"),
    (
        "Ask whoever invited you for another.",
        "Pídele otra a quien te invitó.",
    ),
    ("Create account", "Crear cuenta"),
    ("In this organisation", "En esta organización"),
    ("Invitations", "Invitaciones"),
    ("Invitations waiting", "Invitaciones pendientes"),
    ("Join this organisation", "Únete a esta organización"),
    ("Make a member", "Hacer miembro"),
    ("Make an administrator", "Hacer administrador"),
    (
        "Member — their own projects",
        "Miembro — sus propios proyectos",
    ),
    ("No invitations.", "Sin invitaciones."),
    ("On this node", "En este nodo"),
    (
        "The next page shows a link that works once, for seven days.",
        "La página siguiente muestra un enlace que sirve una vez, durante siete días.",
    ),
    (
        "This invitation is not valid: used, withdrawn or expired.",
        "Esta invitación no es válida: usada, retirada o caducada.",
    ),
    ("This is you", "Este eres tú"),
    ("You were invited as ", "Te invitaron como "),
];

pub fn t(english: &'static str) -> &'static str {
    crate::shell::texts::language::translated(english, TABLE)
}
