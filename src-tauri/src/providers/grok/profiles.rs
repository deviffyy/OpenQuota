use std::{path::Path, sync::Arc};

use super::{auth, GrokClient, GrokError, GrokProvider};
use crate::{
    pricing::PricingStore,
    providers::{is_account_provider_id, provider_family, UsageProvider},
    settings::allocate_account_provider_id,
    storage::Storage,
};

pub(super) struct Profile {
    pub id: String,
    pub identity: String,
}

fn valid_id(id: &str) -> bool {
    provider_family(id) == "grok" && is_account_provider_id(id)
}

pub(crate) fn saved(
    storage: &Arc<Storage>,
    pricing: &Arc<PricingStore>,
) -> Result<Vec<Arc<dyn UsageProvider>>, Box<dyn std::error::Error>> {
    let mut saved = Vec::new();
    for (identity, id, payload) in storage.load_provider_account_records("grok")? {
        let Ok(data) = serde_json::from_str::<serde_json::Value>(&payload) else {
            continue;
        };
        let Some(path) = data["profileHome"]
            .as_str()
            .filter(|p| Path::new(p).is_absolute())
        else {
            continue;
        };
        if valid_id(&id) {
            let mut provider = GrokProvider::at_root(
                storage.clone(),
                pricing.clone(),
                GrokClient::new()?,
                Path::new(path),
            );
            provider.profile = Some(Profile { id, identity });
            saved.push(Arc::new(provider) as Arc<dyn UsageProvider>);
        }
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
        let records = self
            .storage
            .load_provider_account_records("grok")
            .map_err(|_| "Could not read Grok profiles.")?;
        let id = records
            .iter()
            .find(|(key, id, _)| key == &identity && valid_id(id))
            .map(|(_, id, _)| id.clone())
            .unwrap_or_else(|| allocate_account_provider_id(&records, "grok", &identity));
        self.profile = Some(Profile { id, identity });
        Ok(())
    }
}
