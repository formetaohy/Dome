use crate::state::State;

pub trait Component: State + Send + Sync + 'static {}

impl<T: State + Send + Sync + 'static> Component for T {}
