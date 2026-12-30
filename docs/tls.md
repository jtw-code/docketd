# HTTPS and trusted proxies

Use one of two network layouts for the standalone server. In both cases, enroll credentials first as described in the [server guide](server.md), require authentication, and let the client verify the server certificate. A valid server certificate protects the connection. docketed determines the caller from its credentials.

## Direct HTTPS

This TOML example serves MCP at `https://tickets.example.net:8443/mcp`. Give the server a certificate whose DNS subject alternative name includes the client-facing hostname.

```toml
database = "/var/lib/docketed/tickets.sqlite3"
bind = "0.0.0.0:8443"
allowed_hosts = ["tickets.example.net:8443"]
auth = "required"
tls_cert_file = "/run/secrets/fullchain.pem"
tls_key_file = "/run/secrets/server-key.pem"
```

Supply the leaf certificate first, followed by any intermediate certificates in PEM format. Use a matching, unencrypted PEM private key. Keep it outside the repository and mount it read-only for the server account. Use a private directory and restrict key access to that account, UID 10001 in the reference container. Install the root certificate on clients when using a private certificate authority.

The equivalent settings are `--tls-cert-file` and `--tls-key-file` or `DOCKETED_TLS_CERT_FILE` and `DOCKETED_TLS_KEY_FILE`. Both paths are required for HTTPS. An incomplete pair, malformed PEM or mismatched key stops startup. The server loads files at startup using [axum-server’s Rustls configuration](https://docs.rs/axum-server/0.9.2/axum_server/tls_rustls/struct.RustlsConfig.html#method.from_pem_file). The configured [Rustls provider supports TLS 1.2 and 1.3](https://docs.rs/axum-server/0.9.2/axum_server/#cargo-features).

For rotation, provision the new matching chain and key together, restart the process or recreate the container, and confirm a fresh client connection with normal certificate verification enabled. Retain the previous valid pair until the new deployment passes. The reference Compose network has no published ports. Mount the files and arrange connectivity within your deployment before switching the client URL.

## TLS termination at a reverse proxy

The proxy can terminate client TLS and forward HTTP to a dedicated private listener. Keep the cleartext hop on a protected network or the same host. Restrict access to the proxy using network policy as well as docketed’s exact peer check. Anyone who can observe a cleartext hop can read its bearer credentials.

For a proxy on the same host, bind the backend to loopback and opt in with `trusted_proxy`. Omit the backend TLS pair in this layout.

```toml
database = "/var/lib/docketed/tickets.sqlite3"
bind = "127.0.0.1:47831"
trusted_proxy = "127.0.0.1"
allowed_hosts = ["tickets.example.net:8443"]
auth = "required"
```

Use `--trusted-proxy IP` or `DOCKETED_TRUSTED_PROXY` for the same setting. In separate containers, set the value to the proxy’s actual source IP as seen by the backend, and use a private bind address reachable from that proxy. Give the proxy a stable IP or update this setting after any IP change. The check uses the immediate TCP peer. Other peers are rejected even if their headers claim to come from the proxy. Processes sharing the same source address also share that network trust, so keep credential checks enabled.

Proxy requirements include the following.

- Preserve the public `Host` including the explicit port, or rewrite it to a fixed backend authority in `allowed_hosts`. Preserve `Authorization`, `Origin`, the MCP session and protocol headers, and streaming responses.
- Discard client-supplied forwarding headers. A trusted proxy may supply its own forwarding metadata. Requests carrying forwarding headers from untrusted peers are rejected.
- Strip `X-Forwarded-User`, `X-Remote-User`, `X-User-Id` and `X-Actor-Id`. The server rejects these even from a trusted proxy. Forwarding metadata never selects a user, agent or owner.

For example, this NGINX location belongs inside an HTTPS virtual host configured for `tickets.example.net:8443`. Use a dedicated hostname for this service. Route MCP, the shared desktop API, events, OIDC and the [OAuth authorization and discovery paths](credentials.md#register-mcp-oauth-clients). Browser sign-in requires the original callback query and the OIDC cookie. Preserve upstream Set-Cookie responses. Keep access logs free of query strings, cookies and authorization data. See the [NGINX proxy module reference](https://nginx.org/en/docs/http/ngx_http_proxy_module.html#proxy_set_header) for header handling and [streaming behavior](https://nginx.org/en/docs/http/ngx_http_proxy_module.html#proxy_buffering).

```nginx
location ~ ^/(mcp$|api/v1/|oauth/|\.well-known/oauth-(authorization-server$|protected-resource(/mcp)?$)) {
    access_log off;
    proxy_pass http://127.0.0.1:47831;
    proxy_http_version 1.1;
    proxy_buffering off;
    proxy_read_timeout 1h;
    proxy_pass_request_headers off;
    proxy_set_header Host $http_host;
    proxy_set_header Authorization $http_authorization;
    proxy_set_header Origin $http_origin;
    proxy_set_header Cookie $http_cookie;
    proxy_set_header Content-Type $http_content_type;
    proxy_set_header Accept $http_accept;
    proxy_set_header Mcp-Session-Id $http_mcp_session_id;
    proxy_set_header Mcp-Protocol-Version $http_mcp_protocol_version;
    proxy_set_header Last-Event-ID $http_last_event_id;
    proxy_set_header X-Forwarded-Proto https;
    proxy_set_header Connection "";
}
```

## Isolated transport tests

After `npm ci`, run `tests/tls/run.sh`. It creates a private Docker network with no published ports and generates a disposable root and intermediate authority plus separate leaf certificates. Only the public root goes into the client trust store. The native listener explicitly enables unauthenticated access for this isolated test. The proxied backend requires a temporary enrollment credential, and checks that missing and invalid credentials are rejected. The tests cover certificate validation, wrong-name and untrusted-chain rejection, Host and Origin checks, forwarding restrictions, backend peer checks and reconnection after restarting the HTTPS listener and proxy. The script removes its temporary containers, volumes, network and image on exit.
