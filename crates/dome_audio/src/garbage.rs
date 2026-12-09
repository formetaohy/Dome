use crate::graph::{BusParams, Layout};
use crate::ring;
use crate::source::Input;
use std::sync::Arc;

pub(crate) enum Garbage {
    Layout(Arc<Layout>),
    Params(Arc<Vec<BusParams>>),
    Bus(Option<String>),
    Voice { input: Input, bus: Option<String> },
}

pub(crate) fn channel(capacity: usize) -> (Queue, Bin) {
    let (producer, consumer) = ring::channel(capacity);
    (
        Queue { producer },
        Bin {
            consumer,
            failure: None,
        },
    )
}

pub(crate) struct Queue {
    producer: ring::Producer<Garbage>,
}

impl Queue {
    pub(crate) fn spare(&self, count: usize) -> bool {
        self.producer.spare(count)
    }

    pub(crate) fn discard(&mut self, garbage: Garbage) {
        assert!(
            self.producer.spare(1),
            "the audio callback releases a voice the {} slots of its queue hold none",
            self.producer.capacity(),
        );
        assert!(
            self.producer.send_with(|| garbage),
            "the audio callback discards into the slot it probed",
        );
    }
}

pub(crate) struct Bin {
    consumer: ring::Consumer<Garbage>,
    failure: Option<Box<str>>,
}

impl Bin {
    pub(crate) fn drain(&mut self) -> usize {
        let mut released = 0;
        while let Some(garbage) = self.consumer.take() {
            match garbage {
                Garbage::Layout(layout) => drop(layout),
                Garbage::Params(params) => drop(params),
                Garbage::Bus(bus) => drop(bus),
                Garbage::Voice { input, bus } => {
                    if self.failure.is_none() {
                        self.failure = input.failure();
                    }
                    drop(input);
                    drop(bus);
                }
            }
            released += 1;
        }
        released
    }

    pub(crate) fn take_failure(&mut self) -> Option<Box<str>> {
        self.failure.take()
    }
}
