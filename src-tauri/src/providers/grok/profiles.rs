use std::{path::Path, sync::Arc};

use super::{auth, GrokClient, GrokError, GrokProvider};
use crate::{
    pricing::PricingStore,
    providers::{folder_profile::FolderProfile, UsageProvider},
    storage::Storage,
};

pub(crate) fn saved(
    storage: &Arc<Storage>,
    pricing: &Arc<PricingStore>,
) -> Result<Vec<Arc<dyn UsageProvider>>, Box<dyn std::error::Error>> {
    let mut saved = Vec::new();
    for (profile, path) in FolderProfile::saved(storage, "grok")? {
        let mut provider =
            GrokProvider::at_root(storage.clone(), pricing.clone(), GrokClient::new()?, &path);
        provider.profile = Some(profile);
        saved.push(Arc::new(provider) as Arc<dyn UsageProvider>);
    }
    Ok(saved)
}

pub(crate) fn prepare(
    storage: Arc<Storage>,
    pricing: Arc<PricingStore>,
    home: &Path,
) -> Result<Arc<dyn UsageProvider>, String> {
    let (default, _) = GrokProvider::automatic_root();
    if default
        .join("auth.json")
        .canonicalize()
        .is_ok_and(|path| home.join("auth.json").canonicalize().as_ref().ok() == Some(&path))
    {
        return Err("Choose a separate Grok folder. The current login is already detected.".into());
    }
    let mut provider = GrokProvider::at_root(
        storage,
        pricing,
        GrokClient::new().map_err(|e| e.to_string())?,
        home,
    );
    provider.bind()?;
    Ok(Arc::new(provider))
}

impl GrokProvider {
    pub(super) fn bind(&mut self) -> Result<(), String> {
        let candidates = self.auth.load_candidates().map_err(|e| e.to_string())?;
        let [state] = candidates.as_slice() else {
            return Err(GrokError::AmbiguousProfile.to_string());
        };
        let (identity, _) =
            auth::login(state).ok_or_else(|| GrokError::MissingIdentity.to_string())?;
        self.profile = Some(FolderProfile::resolve(&self.storage, "grok", identity)?);
        Ok(())
    }
}
