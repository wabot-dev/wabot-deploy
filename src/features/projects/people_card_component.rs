//! Who is in a project, and what each of them may do.

use hypertext::prelude::*;

use crate::domain::values::roles::ProjectRole;
use crate::features::projects::texts::t;
use crate::infra::repositories::access;

pub fn people_card<'a>(
    here: &'a str,
    members: &'a [access::Member],
    allowed: crate::domain::values::roles::Access,
) -> impl Renderable + 'a {
    rsx! {
        <section class="card stack">
            <div class="split">
                <p class="card-label">(t("People"))</p>
                @if allowed.may_administer() {
                    <a class="btn btn-secondary" href=(format!("{here}/people/new"))>(t("Add person"))</a>
                }
            </div>
            @if members.is_empty() {
                <p class="tile-detail">(t("Nobody yet. Administrators of this node reach every project \
                     without being added to it."))</p>
            } @else {
                <table>
                    <thead>
                        <tr>
                            <th>(t("Person"))</th>
                            <th>(t("Can"))</th>
                            <th></th>
                        </tr>
                    </thead>
                    <tbody>
                        @for member in members {
                            <tr>
                                <td>(&member.username)</td>
                                <td>
                                    (role_in_full(member.role))
                                </td>
                                <td class="row-actions">
                                    @if allowed.may_administer() {
                                        <form method="post"
                                              action=(format!(
                                                  "{here}/people/{}/remove", member.account_id
                                              ))>
                                            <button class="btn btn-ghost btn-sm"
                                                    type="submit">(t("Remove"))</button>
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

/// A role and what it lets somebody do.
pub fn role_in_full(role: ProjectRole) -> &'static str {
    match role {
        ProjectRole::Owner => t("Owner — everything here, including who else is in it"),
        ProjectRole::Deployer => t("Deployer — deploy and change services"),
        ProjectRole::Viewer => t("Viewer — look, and change nothing"),
    }
}
