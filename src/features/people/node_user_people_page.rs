//! **This machine's own operators, and nobody else's people.**
//!
//! An organisation's are managed from its own console, by a different
//! page. This one knows nothing about organisations, which is what lets
//! that whole half be deleted without touching it.

use hypertext::prelude::*;

use crate::domain::entities::account::Account;
use crate::features::people::texts::t;
use crate::infra::accounts::invitations::Invitation;
use crate::shell::components::confirm::{confirm, Confirm};
use crate::shell::components::passkey::Passkey;
use crate::shell::layouts::layout;

pub struct People<'a> {
    pub account: &'a Account,
    pub people: &'a [Account],
    pub invitations: &'a [Invitation],
    pub now: i64,
    pub query_error: Option<&'a str>,
    pub verify: Option<&'a crate::infra::accounts::ceremonies::Begun>,
}

pub fn render<'a>(page: &'a People<'a>) -> impl Renderable + 'a {
    let account = page.account;
    let people = page.people;
    let invitations = page.invitations;
    let now = page.now;
    let prompt = Passkey {
        verify: page.verify,
        ..Default::default()
    };
    let link_form = move |id: &str| -> String {
        let form = rsx! {
            <form method="post" action=(format!("/people/{id}/link"))>
                (prompt.fields())
                <button class="btn btn-secondary btn-sm" type="submit">(t("Sign-in link"))</button>
            </form>
        }
        .render()
        .into_inner();
        let rendered = prompt.around(form).render().into_inner();
        rendered
    };
    rsx! {
    <div class="split">
        <h1>(t("People"))</h1>
        <a class="btn" href="/people/invite">(t("Invite somebody"))</a>
    </div>
    @if let Some(message) = &page.query_error {
        (layout::error_note(message))
    }

    <section class="stack">
        <p class="card-label">(t("Accounts"))</p>
        <table>
            <thead>
                <tr><th>(t("Name"))</th><th>(t("On this node"))</th><th></th></tr>
            </thead>
            <tbody>
                @for person in people {
                    <tr>
                        <td>(&person.username)</td>
                        <td>(t(person.role.label()))</td>
                        <td class="row">
                            @if person.id != account.id {
                                <form method="post"
                                      action=(format!("/people/{}/role", person.id))>
                                    <input type="hidden" name="role" value=(
                                        if person.is_admin() { "member" } else { "admin" }
                                    )>
                                    <button class="btn btn-secondary btn-sm" type="submit">
                                        @if person.is_admin() {
                                            (t("Make a member"))
                                        } @else {
                                            (t("Make an administrator"))
                                        }
                                    </button>
                                </form>
                                (confirm(Confirm {
                                    action: &format!("/people/{}/delete", person.id),
                                    label: t("Remove"),
                                    subject: &person.username,
                                    consequence: t("Their passkeys and their place in every project go with the account. It cannot be undone."),
                                    ..Confirm::default()
                                }))
                                (hypertext::Raw::dangerously_create(&link_form(&person.id)))
                                <form method="post"
                                      action=(format!("/people/{}/sign-out", person.id))>
                                    <button class="btn btn-ghost btn-sm" type="submit">
                                        (t("Sign out everywhere"))
                                    </button>
                                </form>
                            } @else {
                                <span class="tile-detail">(t("This is you"))</span>
                            }
                        </td>
                    </tr>
                }
            </tbody>
        </table>
    </section>

    <section class="stack">
        <p class="card-label">(t("Invitations"))</p>
        @if invitations.is_empty() {
            <p class="tile-detail">(t("No invitations."))</p>
        } @else {
            <table>
                <thead>
                    <tr><th>(t("For"))</th><th>(t("State"))</th><th></th></tr>
                </thead>
                <tbody>
                    @for invitation in invitations {
                        <tr>
                            <td>
                                (t(invitation.node_role.label()))
                                @if let Some(name) = &invitation.scope_name {
                                    <div class="tile-detail">
                                        (t("Organisation")) " " (name)
                                    </div>
                                }
                            </td>
                            <td>
                                @if invitation.spent() {
                                    <span class="badge">(t("Used"))</span>
                                } @else if invitation.expired(now) {
                                    <span class="badge badge-warning">(t("Expired"))</span>
                                } @else {
                                    <span class="badge badge-success">
                                        <span class="dot dot-success"></span>(t("Open"))
                                    </span>
                                }
                            </td>
                            <td>
                                @if !invitation.spent() {
                                    <form method="post"
                                          action=(format!(
                                              "/people/invitations/{}/revoke",
                                              invitation.id
                                          ))>
                                        <button class="btn btn-ghost btn-sm"
                                                type="submit">
                                            (t("Withdraw"))
                                        </button>
                                    </form>
                                }
                            </td>
                        </tr>
                    }
                </tbody>
            </table>
        }
    </section>
    }
}
