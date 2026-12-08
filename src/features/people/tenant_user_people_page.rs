use hypertext::prelude::*;

use crate::domain::entities::account::Account;
use crate::domain::values::roles::NodeRole;
use crate::features::people::texts::t;
use crate::infra::accounts::invitations::Invitation;
use crate::shell::components::confirm::{confirm, Confirm};
use crate::shell::components::passkey::Passkey;
use crate::shell::layouts::layout;

pub struct People<'a> {
    pub people: &'a [Account],
    pub live: &'a [&'a Invitation],
    pub account: &'a Account,
    pub query_error: Option<&'a str>,
    pub verify: Option<&'a crate::infra::accounts::ceremonies::Begun>,
}

pub fn render<'a>(page: &'a People<'a>) -> impl Renderable + 'a {
    let People {
        people,
        live,
        account,
        query_error,
        verify: _,
    } = page;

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
        <p class="tagline">(t("Everybody in this organisation. What they can reach is its \
             projects and nothing else on this machine."))</p>

        @if let Some(message) = query_error {
            (layout::error_note(message))
        }

        <section class="stack">
            <p class="card-label">(t("Accounts"))</p>
            <table>
                <thead>
                    <tr>
                        <th>(t("Name"))</th>
                        <th>(t("In this organisation"))</th>
                        <th></th>
                    </tr>
                </thead>
                <tbody>
                    @for person in *people {
                        <tr>
                            <td>(&person.username)</td>
                            <td>
                                @if person.administers_scope() {
                                    (t("Administrator"))
                                } @else {
                                    (t("Member"))
                                }
                            </td>
                            <td class="row">
                                @if person.id != account.id {
                                    <form method="post"
                                          action=(format!("/people/{}/role", person.id))>
                                        <input type="hidden" name="role" value=(
                                            if person.administers_scope() { "member" } else { "admin" }
                                        )>
                                        <button class="btn btn-secondary btn-sm" type="submit">
                                            @if person.administers_scope() {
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

        @if !live.is_empty() {
            <section class="stack">
                <p class="card-label">(t("Invitations waiting"))</p>
                <table>
                    <thead>
                        <tr><th>(t("In this organisation"))</th><th></th></tr>
                    </thead>
                    <tbody>
                        @for invitation in *live {
                            <tr>
                                <td>
                                    @if invitation.node_role == NodeRole::Admin {
                                        (t("Administrator"))
                                    } @else {
                                        (t("Member"))
                                    }
                                </td>
                                <td>
                                    <form method="post" action=(
                                        format!("/people/invitations/{}/revoke", invitation.id)
                                    )>
                                        <button class="btn btn-ghost btn-sm"
                                                type="submit">
                                            (t("Withdraw"))
                                        </button>
                                    </form>
                                </td>
                            </tr>
                        }
                    </tbody>
                </table>
            </section>
        }
    }
}
