use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use bytes::Bytes;

use super::RequestId;

struct CommandMemory {
    limit: usize,
    used: AtomicUsize,
}

struct CommandPermit {
    bytes: usize,
    memory: Arc<CommandMemory>,
}

impl Drop for CommandPermit {
    fn drop(&mut self) {
        self.memory.used.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

pub(crate) struct CommandEnvelope {
    request: RequestId,
    wire: Bytes,
    _memory: CommandPermit,
}

impl CommandEnvelope {
    pub(crate) fn request(&self) -> RequestId {
        self.request
    }

    pub(crate) fn wire(&self) -> &Bytes {
        &self.wire
    }

    pub(crate) fn wire_len(&self) -> usize {
        self.wire.len()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CommandStoreError {
    DuplicateId,
    StaleId,
    CapacityExceeded,
    MissingEnvelope,
}

pub(crate) struct CommandStore {
    entries: HashMap<RequestId, CommandEnvelope>,
    generations: HashMap<u32, u32>,
    memory: Arc<CommandMemory>,
}

impl CommandStore {
    pub(crate) fn new(max_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            generations: HashMap::new(),
            memory: Arc::new(CommandMemory {
                limit: max_bytes,
                used: AtomicUsize::new(0),
            }),
        }
    }

    pub(crate) fn insert(
        &mut self,
        request: RequestId,
        wire: Bytes,
    ) -> Result<(), CommandStoreError> {
        if self.entries.contains_key(&request) {
            return Err(CommandStoreError::DuplicateId);
        }
        if let Some(generation) = self.generations.get(&request.slot()) {
            if request.generation() <= *generation {
                return Err(CommandStoreError::StaleId);
            }
        }

        let bytes = wire.len();
        self.memory
            .used
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(bytes)
                    .filter(|new_used| *new_used <= self.memory.limit)
            })
            .map_err(|_| CommandStoreError::CapacityExceeded)?;
        self.generations
            .insert(request.slot(), request.generation());
        self.entries.insert(
            request,
            CommandEnvelope {
                request,
                wire,
                _memory: CommandPermit {
                    bytes,
                    memory: Arc::clone(&self.memory),
                },
            },
        );
        Ok(())
    }

    pub(crate) fn take_for_dispatch(
        &mut self,
        request: RequestId,
    ) -> Result<CommandEnvelope, CommandStoreError> {
        self.validate_current(request)?;
        self.entries
            .remove(&request)
            .ok_or(CommandStoreError::MissingEnvelope)
    }

    pub(crate) fn restore(&mut self, envelope: CommandEnvelope) {
        let previous = self.entries.insert(envelope.request, envelope);
        assert!(previous.is_none(), "restored duplicate command envelope");
    }

    pub(crate) fn remove_for_cancel(
        &mut self,
        request: RequestId,
    ) -> Result<Option<CommandEnvelope>, CommandStoreError> {
        self.validate_current(request)?;
        Ok(self.entries.remove(&request))
    }

    pub(crate) fn used_bytes(&self) -> usize {
        self.memory.used.load(Ordering::Acquire)
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn command_bytes(&self, request: RequestId) -> Result<usize, CommandStoreError> {
        self.validate_current(request)?;
        self.entries
            .get(&request)
            .map(CommandEnvelope::wire_len)
            .ok_or(CommandStoreError::MissingEnvelope)
    }

    pub(crate) fn command_wire(&self, request: RequestId) -> Result<&Bytes, CommandStoreError> {
        self.validate_current(request)?;
        self.entries
            .get(&request)
            .map(CommandEnvelope::wire)
            .ok_or(CommandStoreError::MissingEnvelope)
    }

    fn validate_current(&self, request: RequestId) -> Result<(), CommandStoreError> {
        match self.generations.get(&request.slot()) {
            Some(generation) if *generation == request.generation() => Ok(()),
            _ => Err(CommandStoreError::StaleId),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_exact_bytes_across_transfer_restore_and_cancel() {
        let mut store = CommandStore::new(5);
        let first = RequestId::from_parts(0, 1);
        let second = RequestId::from_parts(1, 1);
        store.insert(first, Bytes::from_static(b"abc")).unwrap();
        assert_eq!(store.used_bytes(), 3);
        assert_eq!(
            store.insert(second, Bytes::from_static(b"def")),
            Err(CommandStoreError::CapacityExceeded)
        );

        let envelope = store.take_for_dispatch(first).unwrap();
        assert_eq!(store.len(), 0);
        assert_eq!(store.used_bytes(), 3);
        assert_eq!(envelope.wire(), &Bytes::from_static(b"abc"));
        store.restore(envelope);
        assert_eq!(store.used_bytes(), 3);
        drop(store.remove_for_cancel(first).unwrap());
        assert_eq!(store.used_bytes(), 0);
    }

    #[test]
    fn rejects_duplicate_and_stale_generations() {
        let mut store = CommandStore::new(10);
        let first = RequestId::from_parts(2, 1);
        let reused = RequestId::from_parts(2, 2);
        store.insert(first, Bytes::from_static(b"a")).unwrap();
        assert_eq!(
            store.insert(first, Bytes::from_static(b"b")),
            Err(CommandStoreError::DuplicateId)
        );
        drop(store.remove_for_cancel(first).unwrap());
        store.insert(reused, Bytes::from_static(b"b")).unwrap();
        assert_eq!(
            store.insert(first, Bytes::from_static(b"c")),
            Err(CommandStoreError::StaleId)
        );
        drop(store.remove_for_cancel(reused).unwrap());
        assert_eq!(store.used_bytes(), 0);
    }
}
