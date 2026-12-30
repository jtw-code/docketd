use anyhow::{bail, ensure, Context, Result};
use axum::http::uri::Authority;
use serde::Deserialize;
use std::{
    env, fs,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
};

pub const USAGE: &str = "\
docketed-server [--config PATH] [OPTIONS]
docketed-server enroll --database FILE --auth-token-file NEW_FILE --admin-name NAME
docketed-server backup ARCHIVE [--config PATH] [--database SOURCE]
docketed-server verify ARCHIVE
docketed-server restore ARCHIVE [--config PATH] [--database NEW_FILE]

  --database PATH                 Required SQLite database file
  --provider sqlite               Runtime provider (default sqlite)
  --bind IP[:PORT]                Default 127.0.0.1:47831
  --port PORT                     Separate TCP port (1–65535)
  --allowed-host HOST:PORT        Additional HTTP Host, repeatable
  --auth required                 Require enrolled credentials
  --oauth-config PATH             Optional MCP client registrations TOML
  --oidc-config PATH              Optional OpenID Connect policy TOML
  --trusted-proxy IP              Accept requests only from this peer
  --management-bind IP:PORT       Optional private management listener
  --log-level LEVEL               off, error, warn, info (default), debug, trace
  --log-format FORMAT             text (default) or json
  --tls-cert-file PATH            TLS PEM certificate chain
  --tls-key-file PATH             Matching private key
  --allow-unauthenticated         Opt into an isolated unauthenticated instance
  --no-allow-unauthenticated      Restore the loopback restriction
  -h, --help                      Print this help
  -V, --version                   Print the server version

CLI options override DOCKETED_* environment variables and TOML settings.
Legacy DOCKETD_* variables are accepted. Set only one spelling per option.
See docs/server.md for credential references and deployment limitations.";

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Layer {
    provider: Option<String>,
    database: Option<PathBuf>,
    bind: Option<String>,
    port: Option<u16>,
    allowed_hosts: Option<Vec<String>>,
    allow_unauthenticated: Option<bool>,
    database_password_file: Option<PathBuf>,
    auth: Option<String>,
    oauth_config: Option<PathBuf>,
    oidc_config: Option<PathBuf>,
    trusted_proxy: Option<IpAddr>,
    management_bind: Option<SocketAddr>,
    log_level: Option<String>,
    log_format: Option<String>,
    tls_cert_file: Option<PathBuf>,
    tls_key_file: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DatabaseProvider {
    Sqlite,
}

pub struct Settings {
    pub provider: DatabaseProvider,
    pub database: PathBuf,
    pub bind: SocketAddr,
    pub allowed_hosts: Vec<String>,
    pub trusted_proxy: Option<IpAddr>,
    pub management_bind: Option<SocketAddr>,
    pub log_level: String,
    pub log_format: String,
    pub tls: Option<(PathBuf, PathBuf)>,
    pub oauth_config: Option<PathBuf>,
    pub oidc_config: Option<PathBuf>,

    pub allow_unauthenticated: bool,
}

impl Layer {
    fn from_toml(source: &str) -> Result<Self> {
        toml::from_str::<Self>(source).map_err(|error| {
            // TOML's default error display includes the source line. The file
            // might contain a credential entered in the wrong setting.
            let offset = error.span().map_or(0, |span| span.start);
            let line = 1 + source.bytes().take(offset).filter(|b| *b == b'\n').count();
            anyhow::anyhow!(
                "Invalid TOML setting or type near line {line} (byte {offset}). See docs/server.md"
            )
        })
    }

    fn set(&mut self, name: &str, value: String) -> Result<()> {
        ensure!(!value.trim().is_empty(), "Missing value for {name}");
        match name {
            "provider" => self.provider = Some(value),
            "database" => self.database = Some(value.into()),
            "bind" => self.bind = Some(value),
            "port" => self.port = Some(value.parse().context("Invalid port, expected 1–65535")?),
            "database_password_file" => self.database_password_file = Some(value.into()),
            "oauth_config" => self.oauth_config = Some(value.into()),
            "oidc_config" => self.oidc_config = Some(value.into()),
            "auth" => self.auth = Some(value),
            "trusted_proxy" => {
                self.trusted_proxy =
                    Some(value.parse().context("Invalid trusted proxy IP address")?)
            }
            "management_bind" => {
                self.management_bind = Some(
                    value
                        .parse()
                        .context("Expected an IP:PORT management address")?,
                )
            }
            "log_level" => self.log_level = Some(value),
            "log_format" => self.log_format = Some(value),
            "tls_cert_file" => self.tls_cert_file = Some(value.into()),
            "tls_key_file" => self.tls_key_file = Some(value.into()),
            _ => bail!("Unknown server setting {name}. See --help"),
        }
        Ok(())
    }

    fn cli(args: impl IntoIterator<Item = String>) -> Result<(Option<PathBuf>, Self)> {
        let mut args = args.into_iter();
        let mut layer = Self::default();
        let mut config = None;
        while let Some(arg) = args.next() {
            let mut value = || {
                args.next()
                    .filter(|s| !s.starts_with("--") && !s.is_empty())
                    .with_context(|| format!("Missing value for {arg}"))
            };
            match arg.as_str() {
                "--config" => config = Some(PathBuf::from(value()?)),
                "--allowed-host" => layer.allowed_hosts.get_or_insert_default().push(value()?),
                "--allow-unauthenticated" => layer.allow_unauthenticated = Some(true),
                "--no-allow-unauthenticated" => layer.allow_unauthenticated = Some(false),
                _ => {
                    let option = arg
                        .strip_prefix("--")
                        .context("Expected --option. See --help")?;
                    ensure!(!option.contains('='), "Use --option VALUE. See --help");
                    layer.set(&option.replace('-', "_"), value()?)?;
                }
            }
        }
        Ok((config, layer))
    }

    fn environment(
        vars: impl IntoIterator<Item = (String, String)>,
    ) -> Result<(Option<PathBuf>, Self)> {
        let mut layer = Self::default();
        let mut config = None;
        let mut seen = std::collections::HashSet::new();
        for (key, value) in vars {
            let Some(name) = key
                .strip_prefix("DOCKETED_")
                .or_else(|| key.strip_prefix("DOCKETD_"))
            else {
                continue;
            };
            ensure!(
                seen.insert(name.to_ascii_uppercase()),
                "Set only one of DOCKETED_{name} and DOCKETD_{name}"
            );
            match name {
                "CONFIG" => config = Some(value.into()),
                "ALLOWED_HOSTS" => {
                    layer.allowed_hosts =
                        Some(value.split(',').map(|s| s.trim().to_string()).collect())
                }
                "ALLOW_UNAUTHENTICATED" => {
                    layer.allow_unauthenticated = Some(
                        value
                            .parse()
                            .context("ALLOW_UNAUTHENTICATED requires true or false")?,
                    )
                }
                _ => layer.set(&name.to_ascii_lowercase(), value)?,
            }
        }
        Ok((config, layer))
    }
}

impl Settings {
    fn resolve(layers: impl IntoIterator<Item = Layer>) -> Result<Self> {
        let mut bind: SocketAddr = docketed_mcp::ADDRESS.parse()?;
        let mut provider = "sqlite".to_string();
        let mut database = None;
        let mut allow_unauthenticated = false;
        let mut allowed_hosts = Vec::new();
        let (mut cert, mut key, mut proxy) = (None, None, None);
        let mut management_bind = None;
        let mut log_level = String::from("info");
        let mut log_format = String::from("text");
        let mut required = false;
        let mut oauth_config = None;
        let mut oidc_config = None;
        for layer in layers {
            if let Some(auth) = layer.auth {
                ensure!(
                    auth == "required",
                    "Unknown authentication mode. Use required or --allow-unauthenticated"
                );
                required = true;
            }
            oauth_config = layer.oauth_config.or(oauth_config);
            oidc_config = layer.oidc_config.or(oidc_config);
            management_bind = layer.management_bind.or(management_bind);
            log_level = layer.log_level.unwrap_or(log_level);
            log_format = layer.log_format.unwrap_or(log_format);
            cert = layer.tls_cert_file.or(cert);
            key = layer.tls_key_file.or(key);
            proxy = layer.trusted_proxy.or(proxy);
            ensure!(
                layer.database_password_file.is_none(),
                "Database credentials are unsupported by SQLite"
            );
            if let Some(address) = layer.bind {
                if let Ok(ip) = address.parse::<IpAddr>() {
                    bind.set_ip(ip);
                } else {
                    ensure!(
                        layer.port.is_none(),
                        "Specify a port in bind or port only once per source"
                    );
                    bind = address
                        .parse()
                        .context("Invalid bind address. Expected IP or IP:PORT")?;
                }
            }
            if let Some(port) = layer.port {
                bind.set_port(port);
            }
            if let Some(name) = layer.provider {
                provider = name;
            }
            if let Some(path) = layer.database {
                database = Some(path);
            }
            if let Some(hosts) = layer.allowed_hosts {
                allowed_hosts = hosts;
            }
            if let Some(allow) = layer.allow_unauthenticated {
                allow_unauthenticated = allow;
            }
        }
        let provider = match provider.as_str() {
            "sqlite" => DatabaseProvider::Sqlite,
            _ => bail!("Unsupported database provider. Choose sqlite"),
        };
        ensure!(bind.port() != 0, "Invalid port, expected 1–65535");
        ensure!(
            !management_bind.is_some_and(|addr| addr.port() == 0 || addr == bind),
            "Specify a distinct management address with a nonzero port"
        );
        ensure!(
            matches!(
                log_level.as_str(),
                "off" | "error" | "warn" | "info" | "debug" | "trace"
            ),
            "Invalid log level"
        );
        ensure!(
            matches!(log_format.as_str(), "text" | "json"),
            "Invalid log format"
        );
        let tls = match (cert, key) {
            (Some(c), Some(k)) => Some((c, k)),
            (None, None) => None,
            _ => bail!("Provide both TLS certificate and key files"),
        };
        ensure!(
            !required || !allow_unauthenticated,
            "Choose one authentication mode"
        );
        ensure!(bind.ip().is_loopback() || allow_unauthenticated ||
            (required && (tls.is_some() || proxy.is_some())),
            "Remote credentials require TLS or a trusted proxy. Only use --allow-unauthenticated on an isolated network.");
        ensure!(
            (oidc_config.is_none() && oauth_config.is_none())
                || (required && (tls.is_some() || proxy.is_some())),
            "OpenID Connect requires --auth required and TLS or a trusted proxy"
        );
        for host in &allowed_hosts {
            let authority = host
                .parse::<Authority>()
                .context("Expected allowed Host in HOST:PORT form")?;
            ensure!(
                !authority.host().is_empty()
                    && !host.contains(['@', '*'])
                    && authority.port_u16().is_some_and(|p| p != 0),
                "Expected allowed Host in HOST:PORT form"
            );
        }
        // Browsers and the desktop omit the default HTTPS port from Host.
        // Keep the allowlist explicit, and permit the equivalent spelling.
        if tls.is_some() || proxy.is_some() {
            let https: Vec<_> = allowed_hosts
                .iter()
                .filter_map(|h| h.strip_suffix(":443").map(str::to_owned))
                .collect();
            allowed_hosts.extend(https);
        }
        let database = database
            .context("Supply a database file with --database PATH, TOML or DOCKETED_DATABASE")?;
        let path = database.to_string_lossy();
        ensure!(
            !path.trim().is_empty() && path != ":memory:" && !path.starts_with("file:"),
            "Use a persistent SQLite file path for database"
        );
        Ok(Self {
            provider,
            database,
            bind,
            allowed_hosts,
            management_bind,
            log_level,
            log_format,
            trusted_proxy: proxy,
            tls,
            oauth_config,
            oidc_config,
            allow_unauthenticated,
        })
    }

    pub fn load(args: Vec<String>) -> Result<Self> {
        let (cli_path, cli) = Layer::cli(args)?;
        let vars = env::vars_os()
            .filter(|(k, _)| {
                let k = k.to_string_lossy();
                k.starts_with("DOCKETED_") || k.starts_with("DOCKETD_")
            })
            .map(|(k, v)| {
                Ok((
                    k.into_string().ok().context("Invalid environment key")?,
                    v.into_string()
                        .ok()
                        .context("Server environment values must be valid UTF-8")?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        let (env_path, env) = Layer::environment(vars)?;
        let file = if let Some(path) = cli_path.or(env_path) {
            let source = fs::read_to_string(&path)
                .with_context(|| format!("Cannot read config {}", path.display()))?;
            Layer::from_toml(&source)?
        } else {
            Layer::default()
        };
        Self::resolve([file, env, cli])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(source: &str, vars: &[(&str, &str)], args: &[&str]) -> Result<Settings> {
        let file = Layer::from_toml(source)?;
        let (_, env) =
            Layer::environment(vars.iter().map(|(k, v)| (k.to_string(), v.to_string())))?;
        let (_, cli) = Layer::cli(args.iter().map(|s| s.to_string()))?;
        Settings::resolve([file, env, cli])
    }

    #[test]
    fn old_and_new_deployment_settings_cannot_silently_override_one_another() {
        let s = settings(
            "",
            &[("DOCKETD_DATABASE", "db"), ("DOCKETED_PORT", "47899")],
            &[],
        )
        .unwrap();
        assert_eq!(s.database, PathBuf::from("db"));
        assert_eq!(s.bind.port(), 47899);
        let mut pair = [
            ("DOCKETD_DATABASE", "private"),
            ("DOCKETED_DATABASE", "other"),
        ];
        for _ in 0..2 {
            let error = settings("", &pair, &[]).err().unwrap().to_string();
            assert!(error.contains("only one") && !error.contains("private"));
            pair.reverse();
        }
        assert!(settings(
            "",
            &[("DOCKETED_DATABASE", "db"), ("DOCKETED_TYP0", "x")],
            &[]
        )
        .is_err());
    }

    #[test]
    fn loopback_defaults_require_persistent_storage() {
        let settings = settings("database = 'db.sqlite3'", &[], &[]).unwrap();
        assert_eq!(settings.bind.to_string(), "127.0.0.1:47831");
        assert_eq!(settings.provider, DatabaseProvider::Sqlite);
        assert!(settings.allowed_hosts.is_empty());
        assert!(settings.management_bind.is_none());
        assert_eq!(settings.log_format, "text");
        assert_eq!(settings.log_level, "info");
    }

    #[test]
    fn management_is_opt_in_and_logs_follow_precedence() {
        let s = settings(
            "database='db'\nlog_level='warn'",
            &[
                ("DOCKETD_LOG_LEVEL", "debug"),
                ("DOCKETD_LOG_FORMAT", "json"),
            ],
            &[
                "--management-bind",
                "127.0.0.1:9091",
                "--log-level",
                "trace",
            ],
        )
        .unwrap();
        assert_eq!(s.management_bind.unwrap().port(), 9091);
        assert_eq!(s.log_level, "trace");
        assert_eq!(s.log_format, "json");
        for arg in [
            ["--log-format", "bogus"],
            ["--log-level", "bogus"],
            ["--management-bind", "127.0.0.1:0"],
            ["--management-bind", "127.0.0.1:47831"],
        ] {
            assert!(settings("database='db'", &[], &arg).is_err());
        }
    }

    #[test]
    fn precedence_preserves_independent_address_and_port() {
        let file = "database='a'\nbind='127.0.0.1:1122'\nallowed_hosts=['a:1']";
        let vars = [
            ("DOCKETD_DATABASE", "b"),
            ("DOCKETD_PORT", "4567"),
            ("DOCKETD_ALLOWED_HOSTS", "one:1, two:2"),
        ];
        let env = settings(file, &vars, &[]).unwrap();
        assert_eq!(env.database, PathBuf::from("b"));
        assert_eq!(env.bind.to_string(), "127.0.0.1:4567");
        assert_eq!(env.allowed_hosts, ["one:1", "two:2"]);
        let cli = settings(
            file,
            &vars,
            &[
                "--bind",
                "::1",
                "--database",
                "c",
                "--allowed-host",
                "three:3",
                "--allowed-host",
                "[::1]:4",
            ],
        )
        .unwrap();
        assert_eq!(cli.database, PathBuf::from("c"));
        assert_eq!(cli.bind.to_string(), "[::1]:4567");
        assert_eq!(cli.allowed_hosts, ["three:3", "[::1]:4"]);
    }

    #[test]
    fn network_opt_in_can_be_revoked() {
        let file = "database='db'\nbind='0.0.0.0'";
        let allow = [("DOCKETD_ALLOW_UNAUTHENTICATED", "true")];
        assert!(settings(file, &[], &[]).is_err());
        assert!(settings(file, &[], &["--allow-unauthenticated"]).is_ok());
        assert!(settings(file, &allow, &[]).is_ok());
        assert!(settings(file, &allow, &["--no-allow-unauthenticated"]).is_err());
        assert!(settings(file, &[("DOCKETD_ALLOW_UNAUTHENTICATED", "yes")], &[]).is_err());
    }

    #[test]
    fn oidc_requires_authenticated_transport_and_resolves_like_other_files() {
        let base = "database='db'\noidc_config='file'";
        assert!(settings(base, &[], &["--allow-unauthenticated"]).is_err());
        assert!(settings(base, &[], &["--auth", "required"]).is_err());
        let opts = [
            "--auth",
            "required",
            "--trusted-proxy",
            "127.0.0.1",
            "--allowed-host",
            "tickets.example.org:443",
            "--oidc-config",
            "cli",
        ];
        let selected = settings(base, &[("DOCKETD_OIDC_CONFIG", "env")], &opts).unwrap();
        assert_eq!(selected.oidc_config, Some(PathBuf::from("cli")));
        assert_eq!(
            selected.allowed_hosts,
            ["tickets.example.org:443", "tickets.example.org"]
        );
        let inherited = settings(base, &[("DOCKETD_OIDC_CONFIG", "env")], &opts[..6]).unwrap();
        assert_eq!(inherited.oidc_config, Some(PathBuf::from("env")));
    }

    #[test]
    fn reject_invalid_or_unsupported_settings() {
        for file in [
            "",
            "database=''",
            "database=':memory:'",
            "database='file:temp?mode=memory'",
            "database='db'\nport=65536",
            "database='db'\nport=0",
            "database='db'\nport=1\nbind='127.0.0.1:2'",
            "database='db'\nallowed_hosts=['*']",
            "database='db'\nallowed_hosts=['internal']",
            "database='db'\nprovider='postgres'",
            "database='db'\nunknown=true",
        ] {
            assert!(settings(file, &[], &[]).is_err(), "{file}");
        }
        assert!(settings("database='db'", &[("DOCKETD_TYP0", "abc")], &[]).is_err());
        for args in [
            &["--bind", "bad"][..],
            &["--database"],
            &["--provider", "--port"],
            &["--port", "123456"],
        ] {
            assert!(settings("database='db'", &[], args).is_err());
        }
    }

    #[test]
    fn credential_references_fail_closed_without_exposing_values() {
        for key in [
            "tls_cert_file",
            "tls_key_file",
            "database_password_file",
            "auth_token_file",
            "token",
        ] {
            let source = format!("database='db'\n{key}='private-value'");
            let err = settings(&source, &[], &["--allow-unauthenticated"])
                .err()
                .unwrap();
            assert!(!format!("{err:#}").contains("private-value"));
        }
        let err = Layer::from_toml("database='db'\nbad='☃'").err().unwrap();
        assert!(err.to_string().contains("line 2"));
        assert!(settings(
            "database='db'",
            &[("DOCKETD_AUTH_TOKEN_FILE", "private")],
            &[]
        )
        .is_err());
        assert!(settings("database='db'", &[], &["--tls-key-file", "private"]).is_err());
    }
}
