/// A database or a bucket of the project for a service to hold, and the
/// variables that take its facts. Never a value: what each variable is
/// set to is the node's to work out.
#[derive(Debug, Clone, Default)]
pub struct ConnectServiceRequest {
    /// The slug of the database or the store.
    pub to: String,
    /// The bucket, when it is a store.
    pub bucket: Option<String>,
    /// `read`, `write`, or `all` for a database.
    pub access: String,
    /// `KEY=field` pairs, as `DATABASE_URL=url`.
    pub variables: Vec<(String, String)>,
}
