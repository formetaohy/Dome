use dome_ecs::{State, StateHasher};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ViewLayout {
    #[default]
    Single,
    Columns,
    Rows,
    Stereo {
        separation: f32,
    },
}

impl ViewLayout {
    pub const NAMES: &'static [&'static str] = &["single", "columns", "rows", "stereo"];

    pub fn name(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Columns => "columns",
            Self::Rows => "rows",
            Self::Stereo { .. } => "stereo",
        }
    }

    pub fn of_name(name: &str) -> Option<Self> {
        match name {
            "single" => Some(Self::Single),
            "columns" => Some(Self::Columns),
            "rows" => Some(Self::Rows),
            "stereo" => Some(Self::Stereo { separation: 0.0 }),
            _ => None,
        }
    }

    pub fn check(self, what: &str) -> Result<(), String> {
        if let Self::Stereo { separation } = self
            && (!separation.is_finite() || separation <= 0.0)
        {
            return Err(format!(
                "{what} holds the eye separation {separation}, which separates no eyes",
            ));
        }
        Ok(())
    }
}

impl State for ViewLayout {
    fn feed_state(&self, state: &mut StateHasher) {
        state.feed_text(self.name());
        if let Self::Stereo { separation } = self {
            state.feed_f32(*separation);
        }
    }
}
