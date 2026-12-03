use anyhow::{Context, Result, ensure};
use tauri::Url;

/// Prefix mirror: the mirror serves `<prefix><official https URL>`. Override at run time with
/// `LETSCHAT_MIRROR_PREFIX`.
pub(super) const DEFAULT_MIRROR_PREFIX: &str = "https://dl.dusk1ng.dev/";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Source {
    Github,
    Mirror,
}

impl Source {
    pub(super) fn parse(value: &str) -> Result<Self> {
        match value {
            "github" => Ok(Self::Github),
            "mirror" => Ok(Self::Mirror),
            other => anyhow::bail!("未知的更新源 {other:?}"),
        }
    }
}

/// The mirror prefix in force and whether the user (not the build) chose it.
pub(super) struct Prefix {
    pub url: Url,
    pub overridden: bool,
}

impl Prefix {
    pub(super) fn new(overridden: Option<&str>) -> Result<Self> {
        let text = overridden.filter(|text| !text.trim().is_empty());
        let url =
            Url::parse(text.unwrap_or(DEFAULT_MIRROR_PREFIX).trim()).context("镜像前缀无效")?;
        ensure!(
            url.scheme() == "https"
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
                && url.path().ends_with('/'),
            "镜像前缀须为以 / 结尾的 HTTPS 地址"
        );
        Ok(Self {
            url,
            overridden: text.is_some(),
        })
    }
}

fn require_https(url: &Url) -> Result<()> {
    ensure!(
        url.scheme() == "https"
            && url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none(),
        "更新地址须为 HTTPS"
    );
    Ok(())
}

/// `<prefix><official>`, e.g. `https://dl.dusk1ng.dev/https://github.com/…`.
pub(super) fn through_mirror(prefix: &Prefix, official: &Url) -> Result<Url> {
    require_https(official)?;
    Url::parse(&format!("{}{}", prefix.url, official)).context("镜像地址无效")
}

/// Where the update manifest is read from.
pub(super) fn manifest_endpoint(source: Source, channel: &Url, prefix: &Prefix) -> Result<Url> {
    require_https(channel)?;
    match source {
        Source::Github => Ok(channel.clone()),
        Source::Mirror => through_mirror(prefix, channel),
    }
}

/// Where the installer is downloaded from. The mirror is only a transport: the minisign
/// signature and the signed statement are checked on the downloaded bytes whichever source
/// served them, so a wrong or hostile mirror can only make the update fail.
pub(super) fn download_url(
    source: Source,
    official: &Url,
    manifest_mirror: Option<&str>,
    prefix: &Prefix,
) -> Result<Url> {
    require_https(official)?;
    if source == Source::Github {
        return Ok(official.clone());
    }
    let advertised = manifest_mirror.filter(|_| !prefix.overridden);
    let Some(advertised) = advertised else {
        return through_mirror(prefix, official);
    };
    let advertised = Url::parse(advertised).context("清单里的镜像地址无效")?;
    require_https(&advertised)?;
    ensure!(
        advertised.path_segments().and_then(Iterator::last)
            == official.path_segments().and_then(Iterator::last),
        "清单里的镜像地址与安装包不匹配"
    );
    Ok(advertised)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn official() -> Url {
        Url::parse(
            "https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/download/v1.5.0/LANChat-Setup-x64.exe",
        )
        .unwrap()
    }

    #[test]
    fn source_names_are_exact() {
        assert_eq!(Source::parse("github").unwrap(), Source::Github);
        assert_eq!(Source::parse("mirror").unwrap(), Source::Mirror);
        assert!(Source::parse("GitHub").is_err());
        assert!(Source::parse("").is_err());
    }

    #[test]
    fn default_prefix_is_used_unless_overridden() {
        let default = Prefix::new(None).unwrap();
        assert_eq!(default.url.as_str(), DEFAULT_MIRROR_PREFIX);
        assert!(!default.overridden);
        assert!(!Prefix::new(Some("  ")).unwrap().overridden);
        let custom = Prefix::new(Some("https://mirror.example/gh/")).unwrap();
        assert!(custom.overridden);
    }

    #[test]
    fn prefix_must_be_a_plain_https_directory() {
        for bad in [
            "http://dl.example/",
            "https://dl.example/dir",
            "https://user@dl.example/",
            "https://dl.example/?x=1",
            "https://dl.example/#x",
            "ftp://dl.example/",
            "not a url",
        ] {
            assert!(Prefix::new(Some(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn github_source_never_touches_the_mirror() {
        let prefix = Prefix::new(None).unwrap();
        let channel =
            Url::parse("https://github.com/o/r/releases/latest/download/latest-lan.json").unwrap();
        assert_eq!(
            manifest_endpoint(Source::Github, &channel, &prefix).unwrap(),
            channel
        );
        assert_eq!(
            download_url(
                Source::Github,
                &official(),
                Some("https://evil.example/LANChat-Setup-x64.exe"),
                &prefix
            )
            .unwrap(),
            official()
        );
    }

    #[test]
    fn mirror_source_prefixes_the_official_url() {
        let prefix = Prefix::new(None).unwrap();
        let channel =
            Url::parse("https://github.com/o/r/releases/latest/download/latest-lan.json").unwrap();
        assert_eq!(
            manifest_endpoint(Source::Mirror, &channel, &prefix)
                .unwrap()
                .as_str(),
            "https://dl.dusk1ng.dev/https://github.com/o/r/releases/latest/download/latest-lan.json"
        );
        let url = download_url(Source::Mirror, &official(), None, &prefix).unwrap();
        assert!(
            url.as_str()
                .starts_with("https://dl.dusk1ng.dev/https://github.com/")
        );
        // Sibling files (the signed statement) resolve beside the installer on the mirror too.
        assert_eq!(
            url.join("release-lan.json").unwrap().as_str(),
            "https://dl.dusk1ng.dev/https://github.com/DUSK1NG/cross-language-lan-chatroom/releases/download/v1.5.0/release-lan.json"
        );
    }

    #[test]
    fn manifest_mirror_link_is_used_when_it_names_the_same_installer() {
        let prefix = Prefix::new(None).unwrap();
        let advertised = "https://mirror.example/v1.5.0/LANChat-Setup-x64.exe";
        assert_eq!(
            download_url(Source::Mirror, &official(), Some(advertised), &prefix)
                .unwrap()
                .as_str(),
            advertised
        );
        for bad in [
            "http://mirror.example/v1.5.0/LANChat-Setup-x64.exe",
            "https://mirror.example/v1.5.0/Other-Setup.exe",
            "https://user@mirror.example/v1.5.0/LANChat-Setup-x64.exe",
            "garbage",
        ] {
            assert!(
                download_url(Source::Mirror, &official(), Some(bad), &prefix).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn an_explicit_prefix_beats_the_manifest_link() {
        let prefix = Prefix::new(Some("https://mine.example/")).unwrap();
        let url = download_url(
            Source::Mirror,
            &official(),
            Some("https://mirror.example/v1.5.0/LANChat-Setup-x64.exe"),
            &prefix,
        )
        .unwrap();
        assert!(
            url.as_str()
                .starts_with("https://mine.example/https://github.com/")
        );
    }

    #[test]
    fn a_non_https_official_url_is_refused_for_both_sources() {
        let plain = Url::parse("http://github.com/x/LANChat-Setup-x64.exe").unwrap();
        let prefix = Prefix::new(None).unwrap();
        assert!(download_url(Source::Github, &plain, None, &prefix).is_err());
        assert!(download_url(Source::Mirror, &plain, None, &prefix).is_err());
        assert!(manifest_endpoint(Source::Mirror, &plain, &prefix).is_err());
    }
}
