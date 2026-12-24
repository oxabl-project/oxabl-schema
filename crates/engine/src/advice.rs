use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread::JoinHandle;

use oxabl_schema_advise::Reading;
use oxabl_schema_api::{DatabaseFacts, Failure, Finding, Telemetry};
use oxabl_schema_image::{Digest, Image};

use crate::schema::{READINGS_MAX, SchemaSide};

type Advised = (Arc<Reading>, Vec<Finding>);

/// Findings that another thread works out, so that an edit does not wait.
pub struct Advising {
    digest: Digest,
    measures: u64,
    handle: JoinHandle<Advised>,
}

fn advise(
    image: &Image,
    (facts, history): (Option<&DatabaseFacts>, &[Telemetry]),
    base: Option<&Reading>,
    readings: &AtomicU64,
) -> Advised {
    readings.fetch_add(1, Ordering::Relaxed);
    let reading = Arc::new(base.map_or_else(|| Reading::new(image), |base| base.updated(image)));
    let findings = reading.findings(facts, history);
    (reading, findings)
}

impl SchemaSide {
    fn current(&self) -> Result<(Image, Digest), Failure> {
        let draft = self.work()?.draft.clone();
        let digest = draft.digest();
        Ok((draft, digest))
    }

    fn cached(&self, digest: Digest) -> Option<Arc<Vec<Finding>>> {
        match &self.caches.findings {
            Some((cached, measures, list)) if *cached == digest && *measures == self.measures => {
                Some(Arc::clone(list))
            }
            _ => None,
        }
    }

    fn keep(
        &mut self,
        digest: Digest,
        measures: u64,
        (reading, findings): Advised,
    ) -> Arc<Vec<Finding>> {
        if self.caches.readings.len() >= READINGS_MAX {
            self.caches.readings.pop_front();
        }
        self.caches.readings.push_back((digest, reading));
        let list = Arc::new(findings);
        self.caches.findings = Some((digest, measures, Arc::clone(&list)));
        list
    }

    /// Takes the findings of the other thread when they are done. `true` when
    /// they are of the working copy as it is now.
    pub fn advice_done(&mut self) -> bool {
        let finished = self
            .caches
            .advising
            .as_ref()
            .is_some_and(|advising| advising.handle.is_finished());
        if !finished {
            return false;
        }
        let Some(advising) = self.caches.advising.take() else {
            return false;
        };
        let Ok(advised) = advising.handle.join() else {
            return false;
        };
        self.keep(advising.digest, advising.measures, advised);
        let current = self.current().ok().map(|(_, digest)| digest);
        current == Some(advising.digest) && advising.measures == self.measures
    }

    /// Whether another thread works out findings.
    pub fn advice_pending(&self) -> bool {
        self.caches.advising.is_some()
    }

    /// The findings of the working copy, worked out now when they must be.
    pub fn findings(&mut self) -> Result<Arc<Vec<Finding>>, Failure> {
        let (draft, digest) = self.current()?;
        if let Some(list) = self.cached(digest) {
            return Ok(list);
        }
        let running = self
            .caches
            .advising
            .as_ref()
            .is_some_and(|a| a.digest == digest && a.measures == self.measures);
        if running {
            if let Some(advising) = self.caches.advising.take() {
                if let Ok(advised) = advising.handle.join() {
                    return Ok(self.keep(digest, advising.measures, advised));
                }
            }
        }
        let history = self.measurements()?;
        let facts = self.shared.connected().map(|connected| connected.facts);
        let reading = self.reading(&draft);
        let list = Arc::new(reading.findings(facts.as_ref(), &history));
        self.caches.findings = Some((digest, self.measures, Arc::clone(&list)));
        Ok(list)
    }

    /// The findings to show at once: those of the working copy when they are
    /// known, else the last ones while another thread works the new ones out.
    pub fn findings_shown(&mut self) -> Result<Arc<Vec<Finding>>, Failure> {
        self.advice_done();
        let (draft, digest) = self.current()?;
        if let Some(list) = self.cached(digest) {
            return Ok(list);
        }
        if self.caches.advising.is_some() {
            return Ok(self.last_findings());
        }
        let known = self
            .caches
            .readings
            .iter()
            .any(|(cached, _)| *cached == digest);
        if known || self.caches.findings.is_none() {
            return self.findings();
        }
        let history = self.measurements()?;
        let facts = self.shared.connected().map(|connected| connected.facts);
        let measures = self.measures;
        let readings = Arc::clone(&self.caches.readings_made);
        let base = self.caches.readings.back().map(|(_, r)| Arc::clone(r));
        let spawned = std::thread::Builder::new()
            .name("advice".to_string())
            .spawn(move || {
                advise(
                    &draft,
                    (facts.as_ref(), &history),
                    base.as_deref(),
                    &readings,
                )
            });
        match spawned {
            Ok(handle) => {
                self.caches.advising = Some(Advising {
                    digest,
                    measures,
                    handle,
                });
                Ok(self.last_findings())
            }
            Err(_) => self.findings(),
        }
    }

    fn last_findings(&self) -> Arc<Vec<Finding>> {
        self.caches
            .findings
            .as_ref()
            .map_or_else(Arc::default, |(_, _, list)| Arc::clone(list))
    }
}
