use std::future::Future;

use crate::{JobError, JobResult};

pub trait Volumes: Sync {
    fn create(&self, volume: &str) -> impl Future<Output = JobResult<()>> + Send;
    fn remove(&self, volume: &str) -> impl Future<Output = JobResult<()>> + Send;
    fn copy(&self, from: &str, to: &str) -> impl Future<Output = JobResult<()>> + Send;
    fn empty(&self, volume: &str) -> impl Future<Output = JobResult<()>> + Send;
}

pub async fn replace_content(
    volumes: &impl Volumes,
    target: &str,
    new: &str,
    keep: &str,
    existed: bool,
) -> JobResult<()> {
    if existed {
        volumes.create(keep).await?;
        if let Err(e) = volumes.copy(target, keep).await {
            volumes.remove(keep).await?;
            return Err(e);
        }
    } else {
        volumes.create(target).await?;
    }
    let replaced = async {
        volumes.empty(target).await?;
        volumes.copy(new, target).await
    }
    .await;
    let Err(e) = replaced else {
        if existed {
            volumes.remove(keep).await?;
        }
        return Ok(());
    };
    if !existed {
        volumes.remove(target).await?;
        return Err(e);
    }
    let put_back = async {
        volumes.empty(target).await?;
        volumes.copy(keep, target).await
    }
    .await;
    match put_back {
        Ok(()) => {
            volumes.remove(keep).await?;
            Err(JobError::RestoreFailed(format!("{e}; the volume {target} was put back as it was")))
        }
        Err(back) => Err(JobError::RestoreFailed(format!(
            "{e}; the volume {target} could not be put back ({back}): what it held is in the volume {keep}"
        ))),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::unused_async_trait_impl)]
mod tests {
    use std::collections::{BTreeMap, VecDeque};
    use std::sync::Mutex;

    use super::*;

    #[derive(Default)]
    struct Fake {
        held: Mutex<BTreeMap<String, String>>,
        failing_copies: Mutex<VecDeque<bool>>,
    }

    impl Fake {
        fn with(copies_fail: &[bool]) -> Self {
            let fake = Self::default();
            *fake.held.lock().unwrap() = BTreeMap::from([
                ("data".to_owned(), "old".to_owned()),
                ("new".to_owned(), "restored".to_owned()),
            ]);
            fake.failing_copies.lock().unwrap().extend(copies_fail);
            fake
        }

        fn holds(&self) -> Vec<(String, String)> {
            self.held.lock().unwrap().clone().into_iter().collect()
        }
    }

    fn pairs(held: &[(&str, &str)]) -> Vec<(String, String)> {
        held.iter().map(|(a, b)| ((*a).to_owned(), (*b).to_owned())).collect()
    }

    impl Volumes for Fake {
        async fn create(&self, volume: &str) -> JobResult<()> {
            self.held.lock().unwrap().entry(volume.to_owned()).or_default();
            Ok(())
        }

        async fn remove(&self, volume: &str) -> JobResult<()> {
            self.held.lock().unwrap().remove(volume);
            Ok(())
        }

        async fn copy(&self, from: &str, to: &str) -> JobResult<()> {
            let fails = self.failing_copies.lock().unwrap().pop_front().unwrap_or(false);
            let content = self.held.lock().unwrap().get(from).cloned().unwrap_or_default();
            let content = if fails { "half".to_owned() } else { content };
            self.held.lock().unwrap().insert(to.to_owned(), content);
            if fails { Err(JobError::RestoreFailed("no space".to_owned())) } else { Ok(()) }
        }

        async fn empty(&self, volume: &str) -> JobResult<()> {
            self.held.lock().unwrap().insert(volume.to_owned(), String::new());
            Ok(())
        }
    }

    #[tokio::test]
    async fn the_new_content_replaces_the_old() {
        let fake = Fake::with(&[]);
        replace_content(&fake, "data", "new", "keep", true).await.unwrap();
        assert_eq!(fake.holds(), pairs(&[("data", "restored"), ("new", "restored")]));
    }

    #[tokio::test]
    async fn a_failed_copy_of_the_old_content_leaves_it_untouched() {
        let fake = Fake::with(&[true]);
        assert!(replace_content(&fake, "data", "new", "keep", true).await.is_err());
        assert_eq!(fake.holds(), pairs(&[("data", "old"), ("new", "restored")]));
    }

    #[tokio::test]
    async fn a_failed_swap_puts_the_old_content_back() {
        let fake = Fake::with(&[false, true]);
        assert!(replace_content(&fake, "data", "new", "keep", true).await.is_err());
        assert_eq!(fake.holds(), pairs(&[("data", "old"), ("new", "restored")]));
    }

    #[tokio::test]
    async fn the_old_content_is_kept_when_it_cannot_be_put_back() {
        let fake = Fake::with(&[false, true, true]);
        let error = replace_content(&fake, "data", "new", "keep", true).await.unwrap_err();
        assert!(error.to_string().contains("in the volume keep"), "{error}");
        assert_eq!(fake.held.lock().unwrap().get("keep").map(String::as_str), Some("old"));
    }
}
