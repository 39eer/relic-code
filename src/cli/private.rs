//! Private launch mode checks for the cli layer (relic code).
//!
//! The flag itself lives in `jcode_core::private_mode`; this module turns it
//! on at startup, refuses commands that only exist to talk to remote
//! services, and locks the provider to a local OpenAI-compatible server.

use super::args::{Args, Command};
use super::provider_init::ProviderChoice;
use crate::private_mode;
use anyhow::{Result, bail};

const COMPAT_API_BASE_ENV: &str = "JCODE_OPENAI_COMPAT_API_BASE";

/// Turn private mode on when `--private` or `RELIC_PRIVATE=1` asked for it,
/// then refuse arguments that cannot work without remote services.
pub(crate) fn apply_at_startup(args: &Args) -> Result<()> {
    if !args.private && !private_mode::private_mode() {
        return Ok(());
    }
    let host = configured_compat_api_base()
        .and_then(|base| private_mode::url_host(&base))
        .filter(|host| private_mode::host_is_private(host));
    private_mode::enable(host.as_deref());
    check_args(args)
}

fn configured_compat_api_base() -> Option<String> {
    crate::provider_catalog::load_env_value_from_env_or_config(
        COMPAT_API_BASE_ENV,
        crate::provider_catalog::OPENAI_COMPAT_PROFILE.env_file,
    )
    .map(|value| value.trim().to_string())
    .filter(|value| !value.is_empty())
}

fn check_args(args: &Args) -> Result<()> {
    if args.ssh.is_some() {
        bail!("{}", private_mode::refusal("--ssh"));
    }
    if args.socket.is_some() {
        bail!(
            "{}",
            private_mode::refusal("--socket (a private session uses its own server)")
        );
    }
    if args.provider_profile.is_some() {
        bail!(
            "{}",
            private_mode::refusal("--provider-profile (use -p openai-compatible with JCODE_OPENAI_COMPAT_API_BASE)")
        );
    }
    let refused = match &args.command {
        Some(Command::Login { .. }) => Some("login"),
        Some(Command::Account { .. }) => Some("account"),
        Some(Command::Mobile { .. }) => Some("mobile"),
        Some(Command::Update { .. }) => Some("update"),
        Some(Command::Usage { .. }) => Some("usage"),
        Some(Command::Cloud(..)) => Some("cloud"),
        Some(Command::Pair { .. }) => Some("pair"),
        Some(Command::Companion { .. }) => Some("companion"),
        Some(Command::Dictate { .. }) => Some("dictate"),
        Some(Command::Browser { .. }) => Some("browser"),
        #[cfg(unix)]
        Some(Command::ApiBridge { .. }) => Some("api-bridge"),
        _ => None,
    };
    if let Some(name) = refused {
        bail!("{}", private_mode::refusal(&format!("`{name}`")));
    }
    Ok(())
}

/// Provider lock: only the OpenAI-compatible provider. Auto-detection is
/// treated as an explicit OpenAI-compatible choice.
pub(crate) fn lock_provider(choice: &ProviderChoice) -> Result<ProviderChoice> {
    if !private_mode::private_mode() {
        return Ok(*choice);
    }
    for key in ["JCODE_PROVIDER_PROFILE_NAME", "JCODE_NAMED_PROVIDER_PROFILE"] {
        if std::env::var(key).is_ok_and(|value| !value.trim().is_empty()) {
            bail!(
                "private mode only allows the openai-compatible provider; named provider profiles are not allowed ({key} is set)"
            );
        }
    }
    match choice {
        ProviderChoice::OpenaiCompatible | ProviderChoice::Auto => {
            Ok(ProviderChoice::OpenaiCompatible)
        }
        other => bail!(
            "private mode only allows the openai-compatible provider (got '{}'); use -p openai-compatible",
            other.as_arg_value()
        ),
    }
}

/// The OpenAI-compatible base URL must be on a loopback or private address.
pub(crate) fn check_endpoint() -> Result<()> {
    if !private_mode::private_mode() {
        return Ok(());
    }
    let resolved = crate::provider_catalog::resolve_openai_compatible_profile(
        crate::provider_catalog::OPENAI_COMPAT_PROFILE,
    );
    if !private_mode::url_is_private(&resolved.api_base) {
        bail!(
            "private mode only allows a model server on a loopback or private address; '{}' is not one. Set {COMPAT_API_BASE_ENV} to your local server, e.g. http://127.0.0.1:8080/v1",
            resolved.api_base
        );
    }
    Ok(())
}
