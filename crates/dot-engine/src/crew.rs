use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pace {
    /// Sans ralentir le jeu, quitte à montrer d'abord un décor incomplet.
    Smooth,
    /// Avec tout le processeur.
    Blocking,
}

type Job = Box<dyn FnOnce() + Send>;

/// Fils qui fabriquent le décor à côté du jeu.
///
/// Chacun finit un travail avant d'en prendre un autre. Dans un groupe rayon partagé, un fil qui
/// attend la fin d'un calcul commence le travail suivant par-dessus, et finit par épuiser sa pile.
pub(crate) struct Crew {
    shared: Arc<Shared>,
    threads: Vec<JoinHandle<()>>,
    calm: usize,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    bell: Condvar,
}

#[derive(Default)]
struct Queue {
    jobs: VecDeque<(Pace, Job)>,
    is_closed: bool,
}

impl std::fmt::Debug for Crew {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} fils, dont {} pendant le jeu", self.threads.len(), self.calm)
    }
}

impl Crew {
    pub fn new(name: &str) -> Self {
        let all = std::thread::available_parallelism().map_or(4, usize::from);
        let calm = (all / 3).clamp(1, 8);
        let shared = Arc::<Shared>::default();
        let hire = |index: usize| {
            let shared = shared.clone();
            let work = move || shared.work(index < calm);
            std::thread::Builder::new()
                .name(format!("{name} {index}"))
                .spawn(work)
                .inspect_err(|error| log::warn!("fil refusé pour « {name} » : {error}"))
                .ok()
        };
        Self { threads: (0..all).filter_map(hire).collect(), shared, calm }
    }

    /// Travaux à garder d'avance, pour que les fils ne s'arrêtent pas entre deux images.
    pub fn stock(&self, pace: Pace) -> usize {
        match pace {
            Pace::Smooth => self.calm * 2,
            Pace::Blocking => self.threads.len() * 2,
        }
    }

    /// Fait un travail puis livre son résultat, absent si le travail a échoué en route.
    pub fn launch<T>(
        &self,
        pace: Pace,
        work: impl FnOnce() -> T + Send + 'static,
        deliver: impl FnOnce(Option<T>) + Send + 'static,
    ) {
        let job = move || deliver(catch_unwind(AssertUnwindSafe(work)).ok());
        if self.threads.is_empty() {
            return job();
        }
        self.shared.lock().jobs.push_back((pace, Box::new(job)));
        self.shared.bell.notify_all();
    }
}

impl Drop for Crew {
    fn drop(&mut self) {
        {
            let mut queue = self.shared.lock();
            queue.is_closed = true;
            queue.jobs.clear();
        }
        self.shared.bell.notify_all();
        for thread in self.threads.drain(..) {
            // Un fil interrompu a déjà dit pourquoi.
            let _ = thread.join();
        }
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn work(&self, is_calm: bool) {
        // Les calculs parallèles d'un travail restent dans son fil.
        let alone = rayon::ThreadPoolBuilder::new().num_threads(1).build();
        while let Some(job) = self.next(is_calm) {
            match &alone {
                Ok(alone) => alone.install(job),
                Err(_) => job(),
            }
        }
    }

    fn next(&self, is_calm: bool) -> Option<Job> {
        let mut queue = self.lock();
        while !queue.is_closed {
            let pressing = queue.jobs.iter().position(|(pace, _)| *pace == Pace::Blocking);
            let place = pressing.or_else(|| (is_calm && !queue.jobs.is_empty()).then_some(0));
            if let Some((_, job)) = place.and_then(|place| queue.jobs.remove(place)) {
                return Some(job);
            }
            queue = self.bell.wait(queue).unwrap_or_else(PoisonError::into_inner);
        }
        None
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::cell::Cell;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    use rayon::prelude::*;

    use super::{Crew, Pace};

    thread_local!(static DEPTH: Cell<u32> = const { Cell::new(0) });

    #[test]
    fn un_travail_n_en_contient_jamais_un_autre() {
        let crew = Crew::new("essai");
        let (sender, results) = channel();
        for index in 0..400 {
            let sender = sender.clone();
            let pace = if index % 3 == 0 { Pace::Blocking } else { Pace::Smooth };
            let work = || {
                (0..2000u32)
                    .into_par_iter()
                    .with_max_len(1)
                    .map(|value| {
                        let depth = DEPTH.replace(DEPTH.get() + 1);
                        let nested: u32 = (0..4u32).into_par_iter().map(|part| part ^ value).sum();
                        DEPTH.set(depth);
                        nested + depth
                    })
                    .sum::<u32>()
            };
            crew.launch(pace, work, move |sum| sender.send(sum.unwrap()).unwrap());
        }
        let first = results.recv_timeout(Duration::from_secs(30)).unwrap();
        for _ in 1..400 {
            assert_eq!(results.recv_timeout(Duration::from_secs(30)).unwrap(), first);
        }
    }

    #[test]
    fn un_travail_rate_laisse_les_suivants_se_faire() {
        let crew = Crew::new("essai");
        let (sender, results) = channel();
        for index in 0..100 {
            let sender = sender.clone();
            let work = move || {
                assert!(index % 2 == 0, "raté exprès");
                index
            };
            crew.launch(Pace::Blocking, work, move |done| sender.send((index, done)).unwrap());
        }
        for _ in 0..100 {
            let (index, done) = results.recv_timeout(Duration::from_secs(30)).unwrap();
            assert_eq!(done, (index % 2 == 0).then_some(index));
        }
    }
}
