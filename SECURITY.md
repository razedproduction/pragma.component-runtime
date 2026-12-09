# Security policy

## Supported versions

| Version | Supported |
|---|---|
| 0.x (pre-release, design and development) | the latest `main` only |

From 1.0, the latest minor release of 1.x is supported, as in pragma.core.

## Reporting a vulnerability

Please **do not** open a public issue for a security problem. For the runtime this means
anything that untrusted data can trigger (fault-tolerance RT9): a scene, prefab, settings file,
command line or replay that causes a panic, a hang, unbounded memory use, a crash in the
library, or data from one save leaking into another; and anything that defeats the supervisor's
guarantees (a fault that escapes containment, a crash without a report).

Report it privately through GitHub:
[Security → Report a vulnerability](https://github.com/razedproduction/pragma.component-runtime/security/advisories/new).

Include the version or commit, the platform, and the file or a minimal reproduction if you have
one. You should get a first answer within a week. A confirmed issue is fixed in a release and
published as a GitHub security advisory.

The runtime contains no `unsafe` code (`#![forbid(unsafe_code)]` in every crate, DECISIONS #6).
