# Deploying the review server (kind2 → sign.f7z.io)

This is the live deployment of `symbol-gate serve` for the fava repository:
one process reviewing `main` and every open pull request, fronted by Caddy for
TLS and a login, and a timer that publishes the signatures the browser writes.

The three scripts here are the git handling the server shells out to (§ Review
targets and § Multi-target deployment in `docs/REVIEW-API.md`). Keeping them in
the repository is the point — the server binary carries no `git` or `gh` logic,
so the deployment is exactly these files plus the systemd units below.

## Layout on the host

```
/home/pablo/symbol-gate/          this repository (the binary is built here)
/home/pablo/fava/                 the main checkout the server reviews
/home/pablo/symbol-gate-pr/<n>/   a git worktree per reviewed pull request
```

## The scripts

| Script | Role | Invoked as |
| --- | --- | --- |
| `pr-list.sh` | `GET /pulls` — list open PRs as JSON | `SYMBOL_GATE_PR_LIST`, no args |
| `pr-prepare.sh` | Check a PR's head out into a worktree, print its path | `SYMBOL_GATE_PR_PREPARE <number>` |
| `apply-approvals.sh` | Commit + push signatures: `main`, and each PR worktree onto its branch | the timer |

`pr-list.sh` and `pr-prepare.sh` need `gh` authenticated as a user with push
access to the head branches (same-repository PRs). `apply-approvals.sh` pushes
`.symbol-gate/approved` only and never touches source.

## systemd

`symbol-gate.service` — the review server. The two `SYMBOL_GATE_PR_*` variables
turn PR targets on; `HOME` is set so `gh` finds its config.

```ini
[Unit]
Description=Symbol Gate review server (fava)
After=network.target

[Service]
Type=simple
User=pablo
Group=pablo
WorkingDirectory=/home/pablo/fava
Environment=HOME=/home/pablo
Environment=PATH=/home/pablo/.cargo/bin:/usr/local/bin:/usr/bin:/bin
Environment=SYMBOL_GATE_PR_PREPARE=/home/pablo/symbol-gate/deploy/kind2/pr-prepare.sh
Environment=SYMBOL_GATE_PR_LIST=/home/pablo/symbol-gate/deploy/kind2/pr-list.sh
Environment=SYMBOL_GATE_PR_WORKTREES=/home/pablo/symbol-gate-pr
ExecStart=/home/pablo/symbol-gate/target/release/symbol-gate serve --no-open --port 29999
Restart=on-failure
RestartSec=5

[Install]
WantedBy=multi-user.target
```

`symbol-gate-apply-approvals.service` (oneshot) + `.timer` — the committer.

```ini
# symbol-gate-apply-approvals.service
[Unit]
Description=Publish Symbol Gate signatures to their branches
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
User=pablo
Group=pablo
Environment=HOME=/home/pablo
Environment=PATH=/home/pablo/.cargo/bin:/usr/local/bin:/usr/bin:/bin
Environment=SYMBOL_GATE_MAIN=/home/pablo/fava
Environment=SYMBOL_GATE_PR_WORKTREES=/home/pablo/symbol-gate-pr
ExecStart=/home/pablo/symbol-gate/deploy/kind2/apply-approvals.sh

# symbol-gate-apply-approvals.timer
[Timer]
OnBootSec=1min
OnUnitActiveSec=20s
AccuracySec=5s

[Install]
WantedBy=timers.target
```

## Caddy

`sign.f7z.io` terminates TLS and reverse-proxies to `127.0.0.1:29999`. The
server's own login (a NIP-98 event from a trusted key → a bearer token) is the
access control; Caddy adds TLS and may add its own basic-auth in front.

```
sign.f7z.io {
    reverse_proxy 127.0.0.1:29999
}
```

## Updating

```sh
cd /home/pablo/symbol-gate && git pull            # this repo + the scripts
cd frontend && npm ci && npm run build            # rebuild the embedded bundle
cd .. && cargo build --release -p symbol-gate     # rebuild the binary (embeds dist)
sudo systemctl restart symbol-gate
```

The scripts are read from the checkout at runtime, so a `git pull` alone updates
them; only a binary or bundle change needs the rebuild and restart.
