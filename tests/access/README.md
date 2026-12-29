# Access contract tests

After `npm ci`, run `bash tests/access/run.sh` with Docker Compose available.

Each run creates a separate Compose project, builds the locked headless server, enrolls a synthetic administrator and starts the API with authentication required. The server and Node SDK run in separate containers on the same internal network namespace. Loopback belongs to those containers. No port is published. The client reads the new enrollment file through a dedicated read-only volume. It cannot read the SQLite volume.

The checks use the real HTTP API and the official Streamable HTTP MCP client. They cover sign-in, session renewal, sign-out, rotation, revocation, grants, restricted retries, project boundaries, scoped search, saved views, aggregate counts and disabled owners. A cross-project fixture checks that a restricted link stays out of detail, generated history, indexed search, snippets and counts. Failures report the phase and contract without response bodies or tokens.

The runner removes its containers, networks, database, enrollment file and build volume on exit. Smoke tests never use the installed app. This suite uses loopback for transport. The TLS and proxy checks are separate.
