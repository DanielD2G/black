//! Every draw needs objects that its command shares with others. The lists that
//! ended leave theirs here for the next ones. To fill one again costs less than
//! the allocator, which a second thread has to call as well to free them.
use std::sync::{
    Arc, LazyLock, Mutex, MutexGuard, PoisonError,
    atomic::{AtomicUsize, Ordering},
};

/// How many objects change hands at a time, so that threads hardly ever meet.
const PACK: usize = 64;

/// What no thread has a use for now.
pub(super) struct Depot<T> {
    objects: Mutex<Vec<Arc<T>>>,
    // Shows without the lock that there is nothing.
    count: AtomicUsize,
    most: usize,
}

/// What one thread has at hand. Without a depot it is always empty.
pub(super) struct Stock<T> {
    own: Vec<Arc<T>>,
    depot: Option<Arc<Depot<T>>>,
}

impl<T> Default for Stock<T> {
    fn default() -> Self {
        Self {
            own: Vec::new(),
            depot: None,
        }
    }
}

impl<T> Depot<T> {
    /// More than `most` objects are never kept, whatever a frame used once.
    pub(super) fn new(most: usize) -> Self {
        Self {
            objects: Mutex::default(),
            count: AtomicUsize::new(0),
            most,
        }
    }

    pub(super) fn open(self: &Arc<Self>) -> Stock<T> {
        static ENABLED: LazyLock<bool> =
            LazyLock::new(|| std::env::var_os("BLACK_SPARES12").is_none_or(|v| v != "0"));
        Stock {
            own: Vec::new(),
            depot: ENABLED.then(|| Arc::clone(self)),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Arc<T>>> {
        self.objects.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn take(&self, own: &mut Vec<Arc<T>>) {
        if self.count.load(Ordering::Relaxed) == 0 {
            return;
        }
        let mut objects = self.lock();
        let rest = objects.len().saturating_sub(PACK);
        own.extend(objects.drain(rest..));
        self.count.store(objects.len(), Ordering::Relaxed);
    }

    fn give(&self, own: &mut Vec<Arc<T>>) {
        // Dropped after the lock, if there are enough.
        let oldest = own.drain(..PACK);
        let mut objects = self.lock();
        if objects.len() + PACK <= self.most {
            objects.extend(oldest);
            self.count.store(objects.len(), Ordering::Relaxed);
        }
    }
}

impl<T> Stock<T> {
    /// An object that nobody else has. It still holds what it was left with.
    #[inline]
    pub(super) fn take(&mut self) -> Option<Arc<T>> {
        if self.own.is_empty() {
            self.depot.as_ref()?.take(&mut self.own);
        }
        self.own.pop()
    }

    /// Keeps an object unless someone else still has it. `clean` takes out of it
    /// what must not wait here.
    #[inline]
    pub(super) fn give(&mut self, mut object: Arc<T>, clean: impl FnOnce(&mut T)) {
        let Some(depot) = &self.depot else { return };
        // Most commands share theirs with the next one.
        if Arc::strong_count(&object) != 1 {
            return;
        }
        let Some(inner) = Arc::get_mut(&mut object) else {
            return;
        };
        clean(inner);
        self.own.push(object);
        if self.own.len() >= 2 * PACK {
            depot.give(&mut self.own);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_objects_without_an_owner_come_back() {
        let depot = Arc::new(Depot::new(PACK));
        let mut stock = depot.open();
        let (one, two) = (Arc::new(vec![1]), Arc::new(vec![2]));
        let shared = Arc::clone(&one);
        stock.give(one, Vec::clear);
        assert!(stock.take().is_none() && *shared == [1]);
        let address = Arc::as_ptr(&two);
        stock.give(two, |v| v.push(3));
        let mut again = stock.take().unwrap();
        assert_eq!((Arc::as_ptr(&again), &**again), (address, &[2, 3][..]));
        assert!(Arc::get_mut(&mut again).is_some() && stock.take().is_none());
        // One without a depot keeps nothing.
        let mut none = Stock::default();
        none.give(again, |_| unreachable!());
        assert!(none.take().is_none());
    }

    #[test]
    fn what_one_thread_leaves_another_one_finds_up_to_a_limit() {
        const MOST: usize = 4 * PACK;
        let depot = Arc::new(Depot::new(MOST));
        let (mut from, mut to) = (depot.open(), depot.open());
        for i in 0..10 * PACK {
            from.give(Arc::new(i), |_| ());
        }
        assert_eq!(depot.count.load(Ordering::Relaxed), MOST);
        let mut found: Vec<_> = std::iter::from_fn(|| to.take()).map(|i| *i).collect();
        assert_eq!(found.len(), MOST);
        found.extend(std::iter::from_fn(|| from.take()).map(|i| *i));
        found.sort_unstable();
        found.dedup();
        assert_eq!(found.len(), MOST + PACK);
    }

    #[test]
    fn threads_trade_objects_and_none_has_two_owners() {
        let depot = Arc::new(Depot::new(1 << 10));
        std::thread::scope(|scope| {
            let (send, receive) = std::sync::mpsc::sync_channel::<Vec<Arc<[usize; 2]>>>(4);
            let mut stock = depot.open();
            scope.spawn(move || {
                for list in receive {
                    list.into_iter().for_each(|o| stock.give(o, |o| o[0] = 0));
                }
            });
            for thread in 1..=2 {
                let (send, mut stock) = (send.clone(), depot.open());
                scope.spawn(move || {
                    for round in 0..200 {
                        let mut list = Vec::new();
                        for i in 0..300 {
                            let mut object = stock.take().unwrap_or_default();
                            let own = Arc::get_mut(&mut object).unwrap();
                            assert_eq!(own[0], 0);
                            *own = [thread, round * 1000 + i];
                            list.push(Arc::clone(&object));
                            list.push(object);
                        }
                        for (i, o) in list.iter().enumerate() {
                            assert_eq!(**o, [thread, round * 1000 + i / 2]);
                        }
                        send.send(list).unwrap();
                    }
                });
            }
        });
    }
}
