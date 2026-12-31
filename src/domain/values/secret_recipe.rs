//! How the node makes a value nobody has yet.
//!
//! A list, and not a pattern its asker writes: whoever could shape the
//! result could choose it, and this is for a value its asker must not
//! know. The same goes for the sizes — a floor under each, because a
//! value of one byte is known to whoever asked for it.
//!
//! **A private key is one line.** A variable is a line everywhere here:
//! the console's form is `KEY=value` lines, and a PEM written into one
//! would refuse every later save of that form. So a key is its PEM in
//! base64, which is what `openssl genpkey | base64 -w0` gives and what a
//! service decodes in one call, or its PEM with a backslash and an `n`
//! where each line ends, which is how a key is written inside JSON and
//! what a service puts back with one replacement. Its public half is
//! nobody's secret and is handed back, once.

use base64::Engine;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretRecipe {
    Hex(usize),
    Base64(usize),
    Base64Url(usize),
    Password(usize),
    Uuid,
    Ed25519(KeyForm),
    EcP256(KeyForm),
    EcP384(KeyForm),
}

/// How a PEM is made one line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyForm {
    Base64,
    Escaped,
}

impl KeyForm {
    fn line(self, pem: &str) -> String {
        match self {
            KeyForm::Base64 => base64::engine::general_purpose::STANDARD.encode(pem),
            KeyForm::Escaped => pem.replace("\r\n", "\n").replace('\n', "\\n"),
        }
    }

    fn in_words(self) -> &'static str {
        match self {
            KeyForm::Base64 => "its PEM in base64 on one line",
            KeyForm::Escaped => "its PEM on one line, with \\n where each line ends",
        }
    }
}

/// What a recipe made: the value, for the row, and the public half of a
/// key, for whoever asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Made {
    pub value: String,
    pub public: Option<PublicHalf>,
}

/// As PEM, and on one line the way its private half was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicHalf {
    pub pem: String,
    pub line: String,
}

/// PKCS#8 as `openssl genpkey -algorithm ed25519` writes it: this much,
/// then the 32 bytes. The one ring writes carries the public half too,
/// in a second version of the format that older OpenSSLs refuse.
const ED25519_PKCS8: [u8; 16] = [
    0x30, 0x2e, 0x02, 0x01, 0x00, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x04, 0x22, 0x04, 0x20,
];

const USUAL: usize = 32;
const LEAST: usize = 16;
const MOST: usize = 128;

impl SecretRecipe {
    pub const METHODS: &'static str = "hex (32 random bytes as 64 hex characters), base64 (32 \
         random bytes, 44 characters), base64url (32 random bytes, 43 characters safe in a URL), \
         password (32 letters and digits), uuid (a random UUID), and the private keys ed25519, \
         ec-p256 and ec-p384 (PKCS#8, the PEM in base64 on one line, or with \\n where each \
         line ends when written as in ed25519:escaped, and the public half in the answer). hex, \
         base64 and base64url take a number of bytes and password a number of characters, 16 \
         to 128, as in hex:64";

    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let (method, size) = match text.split_once(':') {
            Some((method, size)) => (method.trim(), Some(size.trim())),
            None => (text, None),
        };
        let sized = |what: &str| match size {
            None => Ok(USUAL),
            Some(size) => match size.parse::<usize>() {
                Ok(size) if (LEAST..=MOST).contains(&size) => Ok(size),
                _ => Err(format!(
                    "\"{text}\" asks for {size} {what}: it is a number from {LEAST} to {MOST}."
                )),
            },
        };
        let form = || match size.map(str::to_ascii_lowercase).as_deref() {
            None | Some("base64") => Ok(KeyForm::Base64),
            Some("escaped") => Ok(KeyForm::Escaped),
            Some(_) => Err(format!(
                "\"{text}\": a key has one size and is written base64 or escaped, as in \
                 {method}:escaped."
            )),
        };
        match method.to_ascii_lowercase().as_str() {
            "hex" => Ok(SecretRecipe::Hex(sized("bytes")?)),
            "base64" => Ok(SecretRecipe::Base64(sized("bytes")?)),
            "base64url" => Ok(SecretRecipe::Base64Url(sized("bytes")?)),
            "password" => Ok(SecretRecipe::Password(sized("characters")?)),
            "uuid" if size.is_some() => {
                Err(format!("\"{text}\": a UUID has one size, write uuid."))
            }
            "uuid" => Ok(SecretRecipe::Uuid),
            "ed25519" => Ok(SecretRecipe::Ed25519(form()?)),
            "ec-p256" => Ok(SecretRecipe::EcP256(form()?)),
            "ec-p384" => Ok(SecretRecipe::EcP384(form()?)),
            _ => Err(format!(
                "\"{text}\" is not a way to make a value. The ways there are: {}.",
                Self::METHODS
            )),
        }
    }

    pub fn as_written(self) -> String {
        match self {
            SecretRecipe::Hex(bytes) => format!("hex:{bytes}"),
            SecretRecipe::Base64(bytes) => format!("base64:{bytes}"),
            SecretRecipe::Base64Url(bytes) => format!("base64url:{bytes}"),
            SecretRecipe::Password(characters) => format!("password:{characters}"),
            SecretRecipe::Uuid => "uuid".to_string(),
            SecretRecipe::Ed25519(form) => key_as_written("ed25519", form),
            SecretRecipe::EcP256(form) => key_as_written("ec-p256", form),
            SecretRecipe::EcP384(form) => key_as_written("ec-p384", form),
        }
    }

    pub fn in_words(self) -> String {
        match self {
            SecretRecipe::Hex(bytes) => format!("{} hex characters", bytes * 2),
            SecretRecipe::Base64(bytes) => format!("{bytes} bytes in base64"),
            SecretRecipe::Base64Url(bytes) => format!("{bytes} bytes in URL-safe base64"),
            SecretRecipe::Password(characters) => format!("{characters} letters and digits"),
            SecretRecipe::Uuid => "a random UUID".to_string(),
            SecretRecipe::Ed25519(form) => key_in_words("an Ed25519", form),
            SecretRecipe::EcP256(form) => key_in_words("an EC P-256", form),
            SecretRecipe::EcP384(form) => key_in_words("an EC P-384", form),
        }
    }

    pub fn make(self) -> Result<Made, String> {
        let secret = |value: String| {
            Ok(Made {
                value,
                public: None,
            })
        };
        match self {
            SecretRecipe::Hex(bytes) => secret(wabot::prelude::random::hex(bytes)),
            SecretRecipe::Base64(bytes) => {
                secret(base64::engine::general_purpose::STANDARD.encode(drawn(bytes)))
            }
            SecretRecipe::Base64Url(bytes) => {
                secret(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(drawn(bytes)))
            }
            SecretRecipe::Password(characters) => {
                secret(wabot::prelude::random::alpha_numeric(characters))
            }
            SecretRecipe::Uuid => secret(uuid_of(&drawn(16))),
            SecretRecipe::Ed25519(form) => {
                let mut written = ED25519_PKCS8.to_vec();
                written.extend(drawn(32));
                pair(rcgen::KeyPair::try_from(written.as_slice()), form)
            }
            SecretRecipe::EcP256(form) => pair(
                rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256),
                form,
            ),
            SecretRecipe::EcP384(form) => pair(
                rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384),
                form,
            ),
        }
    }
}

fn key_as_written(method: &str, form: KeyForm) -> String {
    match form {
        KeyForm::Base64 => method.to_string(),
        KeyForm::Escaped => format!("{method}:escaped"),
    }
}

fn key_in_words(kind: &str, form: KeyForm) -> String {
    format!("{kind} private key, {}", form.in_words())
}

fn pair(made: Result<rcgen::KeyPair, rcgen::Error>, form: KeyForm) -> Result<Made, String> {
    let key = made.map_err(|error| format!("The key could not be made: {error}"))?;
    let public = key.public_key_pem();
    Ok(Made {
        value: form.line(&key.serialize_pem()),
        public: Some(PublicHalf {
            line: form.line(&public),
            pem: public,
        }),
    })
}

/// Through the framework's hex, which is the one place that draws from
/// the system's generator: it hands back no bytes, and a second way to
/// draw them here would be a second thing to get wrong.
fn drawn(bytes: usize) -> Vec<u8> {
    let hex = wabot::prelude::random::hex(bytes);
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap_or_default())
        .collect()
}

fn uuid_of(bytes: &[u8]) -> String {
    let mut bytes: [u8; 16] = bytes.try_into().unwrap_or_default();
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;

    #[test]
    fn each_way_makes_what_it_says_it_makes() {
        let made = |written: &str| {
            let made = SecretRecipe::parse(written)
                .expect(written)
                .make()
                .expect("made");
            assert_eq!(made.public, None, "{written}");
            made.value
        };
        let hex = made("hex");
        assert_eq!(hex.len(), 64);
        assert!(hex.chars().all(|c| c.is_ascii_hexdigit()));

        let wide = made("hex:64");
        assert_eq!(wide.len(), 128);

        let plain = made("base64");
        assert_eq!(plain.len(), 44);
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&plain)
            .expect("base64 as openssl writes it");
        assert_eq!(bytes.len(), 32);

        let safe = made("base64url:48");
        assert_eq!(safe.len(), 64);
        assert!(safe
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));

        let password = made("password:20");
        assert_eq!(password.len(), 20);
        assert!(password.chars().all(|c| c.is_ascii_alphanumeric()));

        let uuid = made("UUID");
        assert_eq!(uuid.len(), 36);
        assert_eq!(uuid.as_bytes()[14], b'4');
        assert!(matches!(uuid.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }

    /// A variable is one line on every form here, and a PEM in one
    /// would refuse the next save of the console's.
    #[test]
    fn a_private_key_is_one_line_holding_a_pem_and_its_public_half_is_handed_back() {
        let base64 = |line: &str| {
            String::from_utf8(
                base64::engine::general_purpose::STANDARD
                    .decode(line)
                    .expect("base64"),
            )
            .expect("text")
        };
        let escaped = |line: &str| line.replace("\\n", "\n");
        for (written, opening) in [
            ("ed25519", "MC4CAQAwBQYDK2VwBCIEI"),
            ("ec-p256", "M"),
            ("ec-p384:base64", "M"),
            ("ed25519:escaped", "MC4CAQAwBQYDK2VwBCIEI"),
            ("ec-p256:Escaped", "M"),
            ("ec-p384:escaped", "M"),
        ] {
            let made = SecretRecipe::parse(written)
                .expect(written)
                .make()
                .expect("made");
            let read = |line: &str| match written.to_ascii_lowercase().ends_with("escaped") {
                true => {
                    assert!(line.contains("-----\\n") && line.ends_with("-----\\n"));
                    escaped(line)
                }
                false => {
                    assert!(!line.contains(['\\', '-', ' ']), "{written}");
                    base64(line)
                }
            };
            assert_eq!(made.value.lines().count(), 1, "{written}");
            let pem = read(&made.value);
            assert!(pem.starts_with("-----BEGIN PRIVATE KEY-----\n"), "{pem}");
            assert!(pem.ends_with("-----END PRIVATE KEY-----\n"), "{pem}");
            let body = pem.lines().nth(1).expect("a body");
            assert!(body.starts_with(opening), "{written}: {body}");

            let public = made.public.expect("a public half");
            assert!(public.pem.starts_with("-----BEGIN PUBLIC KEY-----"));
            assert_eq!(public.line.lines().count(), 1, "{written}");
            assert_eq!(read(&public.line), public.pem, "{written}");
            let again = rcgen::KeyPair::from_pem(&pem).expect("a key something else reads");
            assert_eq!(again.public_key_pem(), public.pem, "{written}");
        }
    }

    #[test]
    fn two_values_made_the_same_way_are_not_the_same_value() {
        for written in [
            "hex",
            "base64",
            "base64url",
            "password",
            "uuid",
            "ed25519",
            "ec-p256",
            "ec-p384",
        ] {
            let recipe = SecretRecipe::parse(written).expect("a way");
            assert_ne!(recipe.make(), recipe.make(), "{written}");
        }
        assert!(drawn(32).iter().any(|byte| *byte != 0));
    }

    /// Whoever asks for a value of one byte knows it within 256 guesses,
    /// and whoever names its characters has chosen it.
    #[test]
    fn a_value_its_asker_could_guess_is_refused() {
        for written in [
            "hex:1",
            "hex:15",
            "base64:0",
            "password:8",
            "password:129",
            "hex:-4",
            "hex:many",
            "uuid:4",
            "ed25519:16",
            "ec-p256:32",
            "ec-p384:pem",
            "ed25519:raw",
        ] {
            let refused = SecretRecipe::parse(written).expect_err(written);
            assert!(refused.contains(written), "{refused}");
        }
        for written in ["", "abc123", "literal:hunter2", "[a-c]{3}", "digits", "rsa"] {
            let refused = SecretRecipe::parse(written).expect_err(written);
            assert!(refused.contains("hex:64"), "{refused}");
        }
    }

    #[test]
    fn a_way_is_written_back_as_it_would_be_asked_for() {
        for written in [
            "hex:32",
            "base64:24",
            "base64url:64",
            "password:16",
            "uuid",
            "ed25519",
            "ec-p256",
            "ec-p384",
            "ed25519:escaped",
            "ec-p256:escaped",
            "ec-p384:escaped",
        ] {
            let recipe = SecretRecipe::parse(written).expect("a way");
            assert_eq!(recipe.as_written(), written);
            assert_eq!(SecretRecipe::parse(&recipe.as_written()), Ok(recipe));
        }
    }
}
