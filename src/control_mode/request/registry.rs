use std::sync::Arc;

use super::{RequestControl, RequestId, RequestLifecycle, RequestRoute};

struct Slot {
    generation: u32,
    route: Option<Box<dyn RequestRoute>>,
    control: Option<Arc<RequestControl>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RegistryError {
    Full,
}

pub(crate) struct RequestRegistry {
    slots: Vec<Slot>,
    len: usize,
}

impl RequestRegistry {
    pub(crate) fn new(max_live: usize) -> Self {
        assert!(
            max_live <= u32::MAX as usize,
            "request registry exceeds ID space"
        );
        Self {
            slots: (0..max_live)
                .map(|_| Slot {
                    generation: 0,
                    route: None,
                    control: None,
                })
                .collect(),
            len: 0,
        }
    }

    pub(crate) fn insert(
        &mut self,
        route: Box<dyn RequestRoute>,
        control: Arc<RequestControl>,
    ) -> Result<RequestId, RegistryError> {
        let (index, slot) = self
            .slots
            .iter_mut()
            .enumerate()
            .find(|(_, slot)| slot.route.is_none() && slot.generation != u32::MAX)
            .ok_or(RegistryError::Full)?;
        slot.generation += 1;
        slot.route = Some(route);
        slot.control = Some(control);
        self.len += 1;
        Ok(RequestId::from_parts(index as u32, slot.generation))
    }

    pub(crate) fn get_mut(&mut self, id: RequestId) -> Option<&mut dyn RequestRoute> {
        let slot = self.slots.get_mut(id.slot() as usize)?;
        if slot.generation != id.generation() {
            return None;
        }
        slot.route
            .as_mut()
            .map(|route| route.as_mut() as &mut dyn RequestRoute)
    }

    pub(crate) fn control(&self, id: RequestId) -> Option<Arc<RequestControl>> {
        let slot = self.slots.get(id.slot() as usize)?;
        if slot.generation != id.generation() || slot.route.is_none() {
            return None;
        }
        slot.control.clone()
    }

    pub(crate) fn requested(&self) -> Vec<RequestId> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(index, slot)| {
                let control = slot.control.as_ref()?;
                (slot.route.is_some() && control.lifecycle() == RequestLifecycle::Requested)
                    .then(|| RequestId::from_parts(index as u32, slot.generation))
            })
            .collect()
    }

    pub(crate) fn remove(&mut self, id: RequestId) -> Option<Box<dyn RequestRoute>> {
        let slot = self.slots.get_mut(id.slot() as usize)?;
        if slot.generation != id.generation() {
            return None;
        }
        let route = slot.route.take()?;
        slot.control
            .take()
            .expect("live route must have request control");
        self.len -= 1;
        Some(route)
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::control_mode::protocol::TerminalRecord;
    use crate::control_mode::request::RouteFeedback;
    use crate::control_mode::transport::input::{LineDecoder, TrackedLine};

    fn tracked(text: &str) -> TrackedLine {
        LineDecoder::test_line(text).0
    }

    struct RecordingRoute(Arc<Mutex<Vec<String>>>);

    impl RequestRoute for RecordingRoute {
        fn on_body(&mut self, line: TrackedLine) -> RouteFeedback {
            self.0.lock().unwrap().push(line.as_str().to_string());
            RouteFeedback::Accepted
        }

        fn on_terminal(&mut self, _: TerminalRecord) {}
    }

    fn control() -> Arc<RequestControl> {
        Arc::new(RequestControl::new())
    }

    #[test]
    fn bounds_live_routes_and_rejects_stale_generation() {
        let first_lines = Arc::new(Mutex::new(Vec::new()));
        let second_lines = Arc::new(Mutex::new(Vec::new()));
        let mut registry = RequestRegistry::new(1);
        let first = registry
            .insert(
                Box::new(RecordingRoute(Arc::clone(&first_lines))),
                control(),
            )
            .unwrap();
        assert_eq!(
            registry.insert(
                Box::new(RecordingRoute(Arc::new(Mutex::new(Vec::new())))),
                control(),
            ),
            Err(RegistryError::Full)
        );

        registry.remove(first).unwrap();
        let second = registry
            .insert(
                Box::new(RecordingRoute(Arc::clone(&second_lines))),
                control(),
            )
            .unwrap();
        assert_eq!(first.slot(), second.slot());
        assert_ne!(first.generation(), second.generation());
        assert!(registry.get_mut(first).is_none());
        registry.get_mut(second).unwrap().on_body(tracked("second"));
        assert!(first_lines.lock().unwrap().is_empty());
        assert_eq!(&*second_lines.lock().unwrap(), &["second"]);
    }

    #[test]
    fn heterogeneous_route_types_share_registry() {
        struct CountRoute(usize);
        impl RequestRoute for CountRoute {
            fn on_body(&mut self, _: TrackedLine) -> RouteFeedback {
                self.0 += 1;
                RouteFeedback::Accepted
            }
            fn on_terminal(&mut self, _: TerminalRecord) {}
        }

        let mut registry = RequestRegistry::new(2);
        let strings = Arc::new(Mutex::new(Vec::new()));
        let string_id = registry
            .insert(Box::new(RecordingRoute(Arc::clone(&strings))), control())
            .unwrap();
        let count_id = registry.insert(Box::new(CountRoute(0)), control()).unwrap();
        registry.get_mut(string_id).unwrap().on_body(tracked("row"));
        registry.get_mut(count_id).unwrap().on_body(tracked("row"));
        assert_eq!(registry.len(), 2);
        assert_eq!(&*strings.lock().unwrap(), &["row"]);
    }

    #[test]
    fn repeated_reuse_returns_to_baseline_without_tombstones() {
        let mut registry = RequestRegistry::new(1);
        let lines = Arc::new(Mutex::new(Vec::new()));
        let mut previous = None;
        for _ in 0..10_000 {
            let request = registry
                .insert(Box::new(RecordingRoute(Arc::clone(&lines))), control())
                .unwrap();
            assert_ne!(Some(request), previous);
            assert_eq!(registry.len(), 1);
            registry.remove(request).unwrap();
            assert_eq!(registry.len(), 0);
            assert!(registry.get_mut(request).is_none());
            previous = Some(request);
        }
    }
}
