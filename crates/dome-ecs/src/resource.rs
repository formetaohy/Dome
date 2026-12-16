use crate::state::State;

pub trait Resource: State + Send + Sync + 'static {}

impl<T: State + Send + Sync + 'static> Resource for T {}
