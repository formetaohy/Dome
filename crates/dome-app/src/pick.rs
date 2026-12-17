use dome_render::Pick;
use dome_window::{Event, MouseButton, PointerSource, TouchPhase};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickPhase {
    Hover,
    Press,
    Drag,
    Release,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PickEvent {
    pub pick: Pick,
    pub phase: PickPhase,
    pub source: PointerSource,
    pub view: usize,
    pub position: [f32; 2],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PointerPick {
    pub(crate) phase: PickPhase,
    pub(crate) source: PointerSource,
    pub(crate) position: [f32; 2],
}

#[derive(Default)]
pub(crate) struct PointerPicks {
    queued: Vec<PointerPick>,
}

impl PointerPicks {
    pub(crate) fn observe(&mut self, event: &Event, cursor: Option<[f32; 2]>, left_down: bool) {
        match event {
            Event::Button {
                button: MouseButton::Left,
                pressed: true,
            } => {
                if let Some(position) = cursor {
                    self.push(PointerPick {
                        phase: PickPhase::Press,
                        source: PointerSource::Mouse,
                        position,
                    });
                }
            }
            Event::Button {
                button: MouseButton::Left,
                pressed: false,
            } => {
                if let Some(position) = cursor {
                    self.push(PointerPick {
                        phase: PickPhase::Release,
                        source: PointerSource::Mouse,
                        position,
                    });
                }
            }
            Event::CursorMoved { x, y } => {
                self.push(PointerPick {
                    phase: if left_down {
                        PickPhase::Drag
                    } else {
                        PickPhase::Hover
                    },
                    source: PointerSource::Mouse,
                    position: [*x, *y],
                });
            }
            Event::Touch {
                id,
                phase,
                position,
                ..
            } => {
                let phase = match phase {
                    TouchPhase::Started => PickPhase::Press,
                    TouchPhase::Moved => PickPhase::Drag,
                    TouchPhase::Ended | TouchPhase::Cancelled => PickPhase::Release,
                };
                self.push(PointerPick {
                    phase,
                    source: PointerSource::Touch(*id),
                    position: *position,
                });
            }
            Event::Focused(false) => self.clear(),
            _ => {}
        }
    }

    fn push(&mut self, pick: PointerPick) {
        if let Some(last) = self.queued.last_mut()
            && last.source == pick.source
            && matches!(
                (last.phase, pick.phase),
                (
                    PickPhase::Hover | PickPhase::Drag,
                    PickPhase::Hover | PickPhase::Drag
                )
            )
        {
            *last = pick;
            return;
        }
        self.queued.push(pick);
    }

    pub(crate) fn clear(&mut self) {
        self.queued.clear();
    }

    pub(crate) fn take(&mut self) -> Vec<PointerPick> {
        std::mem::take(&mut self.queued)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(id: u64, phase: TouchPhase, x: f32, y: f32) -> Event {
        Event::Touch {
            id,
            phase,
            position: [x, y],
            force: None,
        }
    }

    #[test]
    fn hover_and_drag_picks_coalesce_while_presses_and_releases_stay_ordered() {
        let mut picks = PointerPicks::default();
        picks.observe(
            &Event::CursorMoved { x: 1.0, y: 2.0 },
            Some([1.0, 2.0]),
            false,
        );
        picks.observe(
            &Event::CursorMoved { x: 3.0, y: 4.0 },
            Some([3.0, 4.0]),
            false,
        );
        assert_eq!(
            picks.take(),
            [PointerPick {
                phase: PickPhase::Hover,
                source: PointerSource::Mouse,
                position: [3.0, 4.0],
            }]
        );
        picks.observe(
            &Event::Button {
                button: MouseButton::Left,
                pressed: true,
            },
            Some([3.0, 4.0]),
            false,
        );
        picks.observe(
            &Event::CursorMoved { x: 5.0, y: 4.0 },
            Some([5.0, 4.0]),
            true,
        );
        picks.observe(
            &Event::CursorMoved { x: 6.0, y: 4.0 },
            Some([6.0, 4.0]),
            true,
        );
        picks.observe(
            &Event::Button {
                button: MouseButton::Left,
                pressed: false,
            },
            Some([6.0, 4.0]),
            true,
        );
        assert_eq!(
            picks.take(),
            [
                PointerPick {
                    phase: PickPhase::Press,
                    source: PointerSource::Mouse,
                    position: [3.0, 4.0],
                },
                PointerPick {
                    phase: PickPhase::Drag,
                    source: PointerSource::Mouse,
                    position: [6.0, 4.0],
                },
                PointerPick {
                    phase: PickPhase::Release,
                    source: PointerSource::Mouse,
                    position: [6.0, 4.0],
                },
            ]
        );
    }

    #[test]
    fn multiple_touches_keep_independent_pointer_sources() {
        let mut picks = PointerPicks::default();
        picks.observe(&touch(1, TouchPhase::Started, 10.0, 20.0), None, false);
        picks.observe(&touch(2, TouchPhase::Started, 30.0, 40.0), None, false);
        picks.observe(&touch(1, TouchPhase::Moved, 11.0, 21.0), None, false);
        picks.observe(&touch(2, TouchPhase::Moved, 31.0, 41.0), None, false);
        picks.observe(&touch(1, TouchPhase::Ended, 11.0, 21.0), None, false);
        let events = picks.take();
        assert_eq!(events.len(), 5);
        assert_eq!(
            events[0],
            PointerPick {
                phase: PickPhase::Press,
                source: PointerSource::Touch(1),
                position: [10.0, 20.0],
            }
        );
        assert_eq!(
            events[1],
            PointerPick {
                phase: PickPhase::Press,
                source: PointerSource::Touch(2),
                position: [30.0, 40.0],
            }
        );
        assert_eq!(
            events[2],
            PointerPick {
                phase: PickPhase::Drag,
                source: PointerSource::Touch(1),
                position: [11.0, 21.0],
            }
        );
        assert_eq!(
            events[3],
            PointerPick {
                phase: PickPhase::Drag,
                source: PointerSource::Touch(2),
                position: [31.0, 41.0],
            }
        );
        assert_eq!(
            events[4],
            PointerPick {
                phase: PickPhase::Release,
                source: PointerSource::Touch(1),
                position: [11.0, 21.0],
            }
        );
    }

    #[test]
    fn focus_loss_drops_queued_pointer_picks() {
        let mut picks = PointerPicks::default();
        picks.observe(
            &Event::CursorMoved { x: 1.0, y: 2.0 },
            Some([1.0, 2.0]),
            false,
        );
        picks.observe(&Event::Focused(false), None, false);
        assert!(picks.take().is_empty());
    }
}
