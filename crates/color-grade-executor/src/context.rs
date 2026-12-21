use std::cell::RefCell;
use std::sync::Arc;

use crate::defer::Defer;
use crate::inner::ThreadPoolScheduler;

thread_local! {
    static CURRENT: RefCell<Option<Arc<ThreadPoolScheduler>>> = const { RefCell::new(None) };
}

pub(crate) fn enter(inner: Arc<ThreadPoolScheduler>) -> Defer<impl FnOnce()> {
    let previous = CURRENT.with(|slot| slot.replace(Some(inner)));
    Defer::new(move || {
        let current = CURRENT.with(|slot| slot.replace(previous));
        drop(current);
    })
}

pub(crate) fn current() -> Arc<ThreadPoolScheduler> {
    CURRENT.with(|slot| slot.borrow().clone()).expect(
        "parallel iterator terminals require ThreadPool::run or a task spawned on this executor",
    )
}
