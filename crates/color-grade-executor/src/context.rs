use std::cell::RefCell;
use std::sync::Arc;

use crate::pool::Inner;

thread_local! {
    static CURRENT: RefCell<Option<Arc<Inner>>> = const { RefCell::new(None) };
}

/// Scoped to one Runnable poll, never to the lifetime of a migrating Future.
pub(crate) struct Current {
    previous: Option<Arc<Inner>>,
}

impl Current {
    pub(crate) fn enter(inner: Arc<Inner>) -> Self {
        Self {
            previous: CURRENT.with(|slot| slot.replace(Some(inner))),
        }
    }
}

impl Drop for Current {
    fn drop(&mut self) {
        let current = CURRENT.with(|slot| slot.replace(self.previous.take()));
        drop(current);
    }
}

pub(crate) fn current() -> Arc<Inner> {
    CURRENT.with(|slot| slot.borrow().clone()).expect(
        "parallel iterator terminals require ThreadPool::install or a task spawned on this executor",
    )
}
