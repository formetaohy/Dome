const KIND_BIT: u32 = 9;
const AXIS_BIT: u32 = 11;
const SIDE_BIT: u32 = 13;
const OTHER_BIT: u32 = 14;
const INCIDENT_MASK: u64 = (1 << KIND_BIT) - 1;

#[derive(Clone, Copy)]
pub(crate) enum Reference {
    Face {
        on_second: bool,
        axis: usize,
        side: bool,
    },
    Edge {
        first: usize,
        second: usize,
    },
}

impl Reference {
    fn bits(self) -> u64 {
        match self {
            Self::Face {
                on_second,
                axis,
                side,
            } => {
                (u64::from(on_second) << KIND_BIT)
                    | ((axis as u64) << AXIS_BIT)
                    | (u64::from(side) << SIDE_BIT)
            }
            Self::Edge { first, second } => {
                (2u64 << KIND_BIT) | ((first as u64) << AXIS_BIT) | ((second as u64) << OTHER_BIT)
            }
        }
    }
}

pub(crate) fn feature(reference: Reference, incident: u64) -> u64 {
    (incident & INCIDENT_MASK) | reference.bits()
}
