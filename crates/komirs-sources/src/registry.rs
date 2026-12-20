use crate::cosplayrule34::CosplayRule34Source;
use crate::declarative::DeclarativeHtmlSource;
use crate::local::LocalFolderSource;
use crate::nhentai::NhentaiSource;
use crate::shinigami::ShinigamiSource;
use crate::voratoon::VoraToonSource;
use komirs_core::{
    ComicSource, NetClient, SourceConfig, SourceConfigMeta, SourceHeaders, SourceInfo, SourceKind,
    SourceOverride,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone)]
pub struct SourceRegistry {
    sources: HashMap<String, Arc<dyn ComicSource>>,
    ordered_ids: Vec<String>,
    extensions_dir: PathBuf,
    local_dir: PathBuf,
    net: NetClient,
}

impl SourceRegistry {
    pub fn load(
        extensions_dir: PathBuf,
        local_dir: PathBuf,
        overrides: &[SourceOverride],
        net: NetClient,
    ) -> Self {
        let mut reg = Self {
            sources: HashMap::new(),
            ordered_ids: Vec::new(),
            extensions_dir,
            local_dir,
            net,
        };
        reg.reload(overrides);
        reg
    }

    pub fn reload(&mut self, overrides: &[SourceOverride]) {
        self.sources.clear();
        self.ordered_ids.clear();

        let ov_map: HashMap<&str, &SourceOverride> = overrides
            .iter()
            .map(|o| (o.source_id.as_str(), o))
            .collect();

        let mut configs = load_toml_configs(&self.extensions_dir);

        // Ensure built-in Shinigami and VoraToon always exist even if extensions folder is missing.
        if !configs.iter().any(|c| c.source.id == "shinigami") {
            configs.insert(
                0,
                SourceConfig {
                    source: SourceConfigMeta {
                        id: "shinigami".into(),
                        name: "Shinigami".into(),
                        kind: SourceKind::ShinigamiApi,
                        lang: "id".into(),
                        enabled: true,
                        base_url: "https://app.shinigami.asia".into(),
                        api_url: Some("https://api.shinigami.io".into()),
                    },
                    headers: SourceHeaders::default(),
                    endpoints: Default::default(),
                    selectors: Default::default(),
                },
            );
        }
        if !configs.iter().any(|c| c.source.id == "voratoon") {
            configs.insert(
                1,
                SourceConfig {
                    source: SourceConfigMeta {
                        id: "voratoon".into(),
                        name: "VoraToon".into(),
                        kind: SourceKind::VoratoonRsc,
                        lang: "id".into(),
                        enabled: true,
                        base_url: "https://voratoon.co".into(),
                        api_url: None,
                    },
                    headers: SourceHeaders::default(),
                    endpoints: Default::default(),
                    selectors: Default::default(),
                },
            );
        }

        for cfg in configs {
            let id = cfg.source.id.clone();
            let ov = ov_map.get(id.as_str()).copied();
            let base_url = ov
                .map(|o| o.base_url.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(cfg.source.base_url.as_str())
                .to_string();
            let api_url = ov
                .and_then(|o| o.api_url.as_deref())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| cfg.source.api_url.clone());
            let cookie = ov
                .map(|o| o.cookie.clone())
                .or_else(|| cfg.headers.cookie.clone())
                .unwrap_or_default();
            let user_agent = ov
                .map(|o| o.user_agent.clone())
                .filter(|s| !s.trim().is_empty())
                .or_else(|| cfg.headers.user_agent.clone())
                .unwrap_or_default();
            let enabled = ov.map(|o| o.enabled).unwrap_or(cfg.source.enabled);

            let src: Arc<dyn ComicSource> = match cfg.source.kind {
                SourceKind::ShinigamiApi => Arc::new(ShinigamiSource {
                    id: id.clone(),
                    name: cfg.source.name,
                    lang: cfg.source.lang,
                    base_url,
                    api_url: api_url.unwrap_or_else(|| "https://api.shinigami.io".into()),
                    user_agent,
                    cookie,
                    enabled,
                    net: self.net.clone(),
                }),
                SourceKind::VoratoonRsc => Arc::new(VoraToonSource {
                    id: id.clone(),
                    name: cfg.source.name,
                    lang: cfg.source.lang,
                    base_url,
                    user_agent,
                    cookie,
                    enabled,
                    net: self.net.clone(),
                }),
                SourceKind::NhentaiApi => Arc::new(NhentaiSource::new(
                    id.clone(),
                    cfg.source.name,
                    cfg.source.lang,
                    base_url,
                    api_url,
                    user_agent,
                    cookie,
                    enabled,
                    self.net.clone(),
                )),
                SourceKind::CosplayRule34 => Arc::new(CosplayRule34Source::new(
                    id.clone(),
                    cfg.source.name,
                    cfg.source.lang,
                    base_url,
                    user_agent,
                    cookie,
                    enabled,
                    self.net.clone(),
                )),
                SourceKind::HtmlSelector => {
                    let mut merged = cfg;
                    merged.source.base_url = base_url;
                    merged.source.api_url = api_url;
                    merged.source.enabled = enabled;
                    Arc::new(DeclarativeHtmlSource {
                        config: merged,
                        cookie_override: cookie,
                        user_agent_override: user_agent,
                        net: self.net.clone(),
                    })
                }
                SourceKind::LocalFolder => Arc::new(LocalFolderSource::new(self.local_dir.clone())),
            };

            self.ordered_ids.push(id.clone());
            self.sources.insert(id, src);
        }

        // Always append LocalFolder source.
        if !self.sources.contains_key("local") {
            let local_src = Arc::new(LocalFolderSource::new(self.local_dir.clone()));
            self.ordered_ids.push("local".into());
            self.sources.insert("local".into(), local_src);
        }
    }

    pub fn set_local_dir(&mut self, dir: PathBuf, overrides: &[SourceOverride]) {
        self.local_dir = dir;
        self.reload(overrides);
    }

    pub fn get(&self, source_id: &str) -> Option<Arc<dyn ComicSource>> {
        self.sources.get(source_id).cloned()
    }

    pub fn list_infos(&self) -> Vec<SourceInfo> {
        self.ordered_ids
            .iter()
            .filter_map(|id| self.sources.get(id).map(|s| s.info()))
            .collect()
    }

    pub fn extensions_dir(&self) -> &Path {
        &self.extensions_dir
    }
}

fn load_toml_configs(dir: &Path) -> Vec<SourceConfig> {
    let mut configs = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return configs;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("toml"))
        .collect();
    paths.sort();

    for path in paths {
        if let Ok(raw) = std::fs::read_to_string(&path) {
            if let Ok(cfg) = toml::from_str::<SourceConfig>(&raw) {
                configs.push(cfg);
            }
        }
    }

    // Put Shinigami and VoraToon first for convenience.
    configs.sort_by_key(|c| match c.source.id.as_str() {
        "shinigami" => 0,
        "voratoon" => 1,
        _ => 2,
    });
    configs
}
