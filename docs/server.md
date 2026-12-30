# Standalone docketed server

The `docketd-server` binary serves Streamable HTTP MCP at `/mcp` using its own SQLite file. The default listener is `127.0.0.1:47831`. The server and desktop share a workspace version. Use a separate database and an unused port if running both.

For shared use, [enroll an administrator and issue individual credentials](api.md), then [configure transport security](tls.md). The example Compose deployment is explicitly unauthenticated on a private network with no host ports. It is intended for isolated tests. Any client on that network can read and change tickets.

## Run with Docker Compose

From a checkout with Docker Compose and BuildKit, run the following commands.

```sh
deploy/compose.sh up --build -d
deploy/compose.sh logs server
deploy/compose.sh exec server docketd-server --version
```

The wrapper reads the version in the root `Cargo.toml` and tags the locally built image `docketd-server:<version>`. The build checks the tag against the compiled version. The [Compose file](../deploy/compose.yaml) uses project name `docketd` unless you set `COMPOSE_PROJECT_NAME`. Keep that name stable across upgrades so Compose reuses the same named volume.

Attach a trusted client to the project's `docketd` network. With the default project name, the Docker network is `docketd_docketd` and the client URL is `http://server:47831/mcp`. Clients should send `Host: server:47831`. Leave browser Origin headers unset for non-browser clients. The host machine has no published port in this setup. The [Docker quick start](getting-started.md#try-the-server-in-docker) includes a read-only request from a temporary client.

The server runs as UID and GID 10001 on a read-only root filesystem. The image expects two mounts.

| Container path | Access | Purpose |
| --- | --- | --- |
| `/etc/docketd/server.toml` | Read-only | [Example TOML](../deploy/server.toml), passed via the image’s default `--config` argument |
| `/var/lib/docketd` | Read-write | Named volume `data` for SQLite and its journal files. A replacement bind mount must be writable by UID 10001. |

Compose restarts the container unless explicitly stopped. To apply an edited config, run `deploy/compose.sh up -d --force-recreate`. To update, [export and verify a backup](backup.md), check out the desired release, and run `deploy/compose.sh up --build -d`. SQLite migrations run on startup. Keep the pre-upgrade export in case you need to restore an older server and matching database.

Use `deploy/compose.sh stop` for a graceful stop, `deploy/compose.sh start` to resume, or `deploy/compose.sh down` to remove containers and the network while retaining the database. **Adding `--volumes` deletes the stored tickets.**

## Run the binary

Build only the headless server with `cargo build --locked --release --package docketd-server`. The [workspace target directory](../.cargo/config.toml) puts the binary in `src-tauri/target/release/` by default. The binary accepts `--help` and `--version`. For an isolated test instance, save this example as `server.toml` in the checkout root and use a fresh database.

```toml
provider = "sqlite"
database = "./server-tickets.sqlite3"
bind = "127.0.0.1"
port = 47832
allow_unauthenticated = true
```

```sh
./src-tauri/target/release/docketd-server --config server.toml
```

The same settings can be supplied directly.

```sh
./src-tauri/target/release/docketd-server --provider sqlite --database ./server-tickets.sqlite3 --bind 127.0.0.1:47832 --allow-unauthenticated
```

## Configuration reference

Precedence from highest to lowest is **CLI flags, environment variables, TOML, defaults**. The server reads one TOML file selected by `--config PATH` or `DOCKETD_CONFIG`. Without either, it skips the TOML layer. Relative file paths start at the server’s working directory. The Docker image supplies `--config /etc/docketd/server.toml` by default. If replacing the image command, include that flag to continue using the mounted file.

| TOML | Environment | CLI | Meaning and default |
| --- | --- | --- | --- |
| `provider` | `DOCKETD_PROVIDER` | `--provider` | Selects the provider at startup. This build supports `sqlite` (default). |
| `database` | `DOCKETD_DATABASE` | `--database` | Required persistent SQLite file path. The parent directory must exist and be writable. SQLite creates a missing file. URI and in-memory databases are rejected. |
| `bind` | `DOCKETD_BIND` | `--bind` | IPv4 or IPv6 address, optionally with port. Defaults to `127.0.0.1`. Use brackets for an IPv6 address with a port, e.g. `[::1]:47832`. |
| `port` | `DOCKETD_PORT` | `--port` | Integer TCP port from 1 to 65535. Default 47831. |
| `allowed_hosts` | `DOCKETD_ALLOWED_HOSTS` | `--allowed-host` | Additional exact HTTP authorities such as `server:47831`. Use a TOML string array, a comma-separated environment value, or repeat the flag. Defaults to no additions. |
| `allow_unauthenticated` | `DOCKETD_ALLOW_UNAUTHENTICATED` | `--allow-unauthenticated`, `--no-allow-unauthenticated` | Explicit anonymous access to an unenrolled workspace. Default `false`. Environment accepts `true` or `false`. |
| `database_password_file` | `DOCKETD_DATABASE_PASSWORD_FILE` | `--database-password-file` | Reserved database credential path. SQLite does not accept this setting. |
| `oauth_config` | `DOCKETD_OAUTH_CONFIG` | `--oauth-config` | Optional [MCP OAuth client file](credentials.md#register-mcp-oauth-clients). Requires authenticated HTTPS or a trusted TLS proxy. |
| `oidc_config` | `DOCKETD_OIDC_CONFIG` | `--oidc-config` | Optional [OpenID Connect policy](oidc.md) file path. Requires authenticated HTTPS or a trusted proxy. |
| `auth` | `DOCKETD_AUTH` | `--auth` | Use `required` for an enrolled server. Authentication is the default on loopback. Outside loopback, explicitly select `required` and configure TLS or a trusted proxy for authenticated access. |
| `trusted_proxy` | `DOCKETD_TRUSTED_PROXY` | `--trusted-proxy` | Exact IP of the only allowed peer when using a reverse proxy. |
| `tls_cert_file` | `DOCKETD_TLS_CERT_FILE` | `--tls-cert-file` | TLS certificate chain PEM file. |
| `management_bind` | `DOCKETD_MANAGEMENT_BIND` | `--management-bind` | Optional separate IP and port for [health, readiness and metrics](monitoring.md). Disabled by default. Restrict this unauthenticated HTTP listener to a private network. |
| `log_level` | `DOCKETD_LOG_LEVEL` | `--log-level` | One of off, error, warn, info (default), debug or trace. |
| `log_format` | `DOCKETD_LOG_FORMAT` | `--log-format` | Standard output in text (default) or json format. |
| `tls_key_file` | `DOCKETD_TLS_KEY_FILE` | `--tls-key-file` | Matching TLS key PEM file. |

A bind address without a port preserves the previously selected port. A bind address with a port overrides both. Specifying a separate port and a combined address in the same layer is an error. The highest-priority host list replaces earlier lists. The MCP transport also allows loopback hostnames and validates browser origins independently.

An unenrolled database requires an explicit anonymous opt-in, even on loopback. An enrolled database always rejects anonymous startup. When adapting the Compose example, remove `allow_unauthenticated = true` before setting `auth = "required"`. The two options conflict. Use `--allowed-host tickets.example.org:443` for a normal HTTPS origin. This also permits the equivalent Host without the default port when TLS or a trusted proxy is configured.

Use file references for credentials and avoid inline secrets in command arguments, environment values and tracked files. The administrator credential file is an output of the offline enrollment command. It is never read from the runtime configuration. The server never silently falls back to plain HTTP when TLS is requested. Unknown TOML keys, unknown `DOCKETD_*` variables and malformed values also fail startup.

## Shutdown and testing

On Unix, send SIGTERM or SIGINT. Ctrl+C also initiates shutdown. The server stops accepting connections, gives active requests two seconds to respond, cancels long-lived MCP sessions and allows another three seconds for HTTP connections to close. The runtime waits for started database workers to finish even if a client disconnects. Compose allows 30 seconds before forcing termination. Reconnect clients after a restart. A port conflict fails startup before the database opens.

After `npm ci`, run `tests/server/run.sh` to exercise the release image. The script uses a random Compose project, a disposable data volume and a separate Node client on an internal network. It queues a ticket write behind a SQLite lock, signals shutdown, releases the lock and verifies a clean exit. It replaces the container and checks the persisted ticket and the port-conflict error. The script removes its own image, containers, network and volume on exit. The regular Docker suite also covers configuration precedence and invalid settings.
