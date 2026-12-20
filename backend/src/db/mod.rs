pub mod api_key;
pub mod database;
pub mod deploy;
pub mod group;
pub mod license;
pub mod node;
pub mod project;
pub mod route;
pub mod server;
pub mod user;

#[derive(Debug, Default)]
pub enum Change<T> {
    #[default]
    Keep,
    Set(Option<T>),
}

impl<T> Change<T> {
    pub const fn is_set(&self) -> bool {
        matches!(self, Self::Set(_))
    }

    pub fn value(self) -> Option<T> {
        match self {
            Self::Keep => None,
            Self::Set(value) => value,
        }
    }
}
