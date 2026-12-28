//! Lazy input adapters and Future operators, driven by the current executor.
//!
//! Construct adapters anywhere, but run terminals inside ThreadPool::run or
//! an executor task. No implicit global pool is created. Operators are Future
//! factories invoked on the driver; their Future bodies run as independent jobs.

use std::future::Future;
use std::iter::{Enumerate, Map, Zip};
use std::slice::{Chunks, ChunksMut, Iter, IterMut};

use crate::context::current;

/// Input-side adapters. Zip and enumerate retain input order and chunk alignment.
pub struct ParallelIter<I> {
    inner: I,
}

impl<I: Iterator> ParallelIter<I> {
    pub fn zip<J: Iterator>(self, other: ParallelIter<J>) -> ParallelIter<Zip<I, J>> {
        ParallelIter {
            inner: self.inner.zip(other.inner),
        }
    }

    pub fn enumerate(self) -> ParallelIter<Enumerate<I>> {
        ParallelIter {
            inner: self.inner.enumerate(),
        }
    }

    /// Construct Future operators lazily; no jobs are submitted until a terminal.
    pub fn map<F, Fut>(self, operator: F) -> FutureIter<Map<I, F>>
    where
        F: FnMut(I::Item) -> Fut,
        Fut: Future + Send,
        Fut::Output: Send,
    {
        FutureIter {
            inner: self.inner.map(operator),
        }
    }

    pub fn collect<C>(self) -> C
    where
        I::Item: Send,
        C: FromIterator<I::Item>,
    {
        self.map(futures::future::ready).collect()
    }

    pub fn max_by_key<F, K>(self, key: F) -> Option<I::Item>
    where
        I::Item: Send,
        F: Fn(&I::Item) -> K + Sync,
        K: Ord + Send,
    {
        self.map(futures::future::ready).max_by_key(key)
    }

    pub fn for_each<F, Fut>(self, operator: F)
    where
        F: FnMut(I::Item) -> Fut,
        Fut: Future<Output = ()> + Send,
    {
        let pool = current();
        pool.map_reduce_blocking(self.inner, operator, |(), ()| ());
    }
}

/// Future-side terminals. Blocking operations accept non-'static borrows; async
/// collection independently spawns owned 'static Futures.
pub struct FutureIter<I> {
    inner: I,
}

impl<I, Fut> FutureIter<I>
where
    I: Iterator<Item = Fut>,
    Fut: Future + Send,
    Fut::Output: Send,
{
    /// Block until child Futures and their borrowed execution envelopes retire.
    /// Results are returned in input order, independently of execution order.
    pub fn collect<C>(self) -> C
    where
        C: FromIterator<Fut::Output>,
    {
        let pool = current();
        pool.map_blocking(self.inner, |future| future)
            .into_iter()
            .collect()
    }

    /// Evaluate each key once. Equal keys select the last item in input order.
    /// Only the current maximum is retained; no result Vec is collected.
    pub fn max_by_key<F, K>(self, key: F) -> Option<Fut::Output>
    where
        F: Fn(&Fut::Output) -> K + Sync,
        K: Ord + Send,
    {
        let pool = current();
        let key = &key;
        pool.map_reduce_blocking(
            self.inner.enumerate(),
            |(index, future)| async move {
                let value = future.await;
                (key(&value), index, value)
            },
            |a, b| {
                if a.0.cmp(&b.0).then(a.1.cmp(&b.1)).is_gt() {
                    a
                } else {
                    b
                }
            },
        )
        .map(|(_, _, value)| value)
    }

    /// Async collection uses 'static children; borrowed tasks must use collect().
    /// Dropping this Future requests cancellation of its spawned children.
    pub async fn collect_async<C>(self) -> C
    where
        Fut: 'static,
        Fut::Output: 'static,
        C: FromIterator<Fut::Output>,
    {
        let pool = current();
        pool.map(self.inner, |future| future)
            .await
            .into_iter()
            .collect()
    }

    /// Like `max_by_key`, but awaits the children cooperatively instead of
    /// blocking the calling thread. Dropping this Future cancels its children.
    pub async fn max_by_key_async<F, K>(self, key: F) -> Option<Fut::Output>
    where
        F: Fn(&Fut::Output) -> K + Sync,
        K: Ord + Send,
    {
        let pool = current();
        let key = &key;
        pool.map_scoped(self.inner.enumerate(), |(index, future)| async move {
            let value = future.await;
            (key(&value), index, value)
        })
        .await
        .into_iter()
        .max_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)))
        .map(|(_, _, value)| value)
    }
}

pub trait IntoParallelIterator: IntoIterator + Sized {
    fn into_par_iter(self) -> ParallelIter<Self::IntoIter>
    where
        Self::Item: Send,
    {
        ParallelIter {
            inner: self.into_iter(),
        }
    }
}

impl<I: IntoIterator> IntoParallelIterator for I {}

pub trait ParallelSlice<T: Sync> {
    fn par_iter(&self) -> ParallelIter<Iter<'_, T>>;
    fn par_chunks(&self, chunk_size: usize) -> ParallelIter<Chunks<'_, T>>;
}

impl<T: Sync> ParallelSlice<T> for [T] {
    fn par_iter(&self) -> ParallelIter<Iter<'_, T>> {
        ParallelIter { inner: self.iter() }
    }
    fn par_chunks(&self, chunk_size: usize) -> ParallelIter<Chunks<'_, T>> {
        ParallelIter {
            inner: self.chunks(chunk_size),
        }
    }
}

pub trait ParallelSliceMut<T: Send> {
    fn par_iter_mut(&mut self) -> ParallelIter<IterMut<'_, T>>;
    fn par_chunks_mut(&mut self, chunk_size: usize) -> ParallelIter<ChunksMut<'_, T>>;
}

impl<T: Send> ParallelSliceMut<T> for [T] {
    fn par_iter_mut(&mut self) -> ParallelIter<IterMut<'_, T>> {
        ParallelIter {
            inner: self.iter_mut(),
        }
    }
    fn par_chunks_mut(&mut self, chunk_size: usize) -> ParallelIter<ChunksMut<'_, T>> {
        ParallelIter {
            inner: self.chunks_mut(chunk_size),
        }
    }
}
