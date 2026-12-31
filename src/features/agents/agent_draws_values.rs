//! Values an agent asks the node to make, because it must not know them.

use std::collections::{BTreeMap, BTreeSet};

use crate::domain::values::secret_recipe::SecretRecipe;
use crate::features::agents::values_made_response::ValuesMadeResponse;

/// Drawn here, between the agent's words and the row: the agent names a
/// variable and a way, and nothing that goes back to it holds the value.
///
/// A name it also wrote a value for is refused rather than settled
/// either way, because one of the two is not what it meant.
pub fn run(
    set: &[(String, String)],
    generate: &[(String, SecretRecipe)],
    held: &BTreeMap<String, String>,
) -> Result<ValuesMadeResponse, String> {
    let mut seen = BTreeSet::new();
    for (name, _) in generate {
        if set.iter().any(|(written, _)| written == name) {
            return Err(format!(
                "{name} is in both set and generate: write its value or have the node make it."
            ));
        }
        if !seen.insert(name.as_str()) {
            return Err(format!("{name} is in generate twice."));
        }
    }
    let said: Vec<String> = generate
        .iter()
        .map(|(name, recipe)| match held.contains_key(name) {
            true => format!(
                "{name} ({}, in place of the value it had)",
                recipe.in_words()
            ),
            false => format!("{name} ({})", recipe.in_words()),
        })
        .collect();
    let mut values = Vec::with_capacity(generate.len());
    let mut public = String::new();
    for (name, recipe) in generate {
        let made = recipe.make()?;
        if let Some(half) = made.public {
            public.push_str(&format!(
                "\nThe public half of {name}, which is nobody's secret and is in no variable \
                 until you set one:\n{}\nOn one line, as a variable takes it and as {name} is \
                 written:\n{}",
                half.pem.trim_end(),
                half.line
            ));
        }
        values.push((name.clone(), made.value));
    }
    Ok(ValuesMadeResponse {
        values,
        say: match said.is_empty() {
            true => String::new(),
            false => format!(" Made by the node, and in no answer: {}.", said.join(", ")),
        },
        public,
    })
}
