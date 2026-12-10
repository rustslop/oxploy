#!/usr/bin/env bash
# Clone the reference projects into ref/ (ignored by git).
#
#   scripts/sync_refs.sh            clone each project at the commit pinned in docs/references.md
#   scripts/sync_refs.sh --latest   update each project to the tip of its default branch
#   ONLY="dokploy coolify" scripts/sync_refs.sh   limit to some projects (the plan check needs all six)
#
# Reference code is read, never run. Nothing here executes code from those repos.
#
# Clones are blobless (--filter=blob:none): full commit and tree history, but
# file blobs are fetched only for the commits we check out. ref/ is ~540 MB
# instead of ~1.4 GB, so CI can cache it between runs. The working tree at the
# pinned commit is complete and readable offline; only `git log -p`/`git show`
# of other commits fetches blobs on demand.
set -eu
cd "$(dirname "$0")/.."
mkdir -p ref
export GIT_LFS_SKIP_SMUDGE=1 GIT_TERMINAL_PROMPT=0

#     name    url                                          branch  pinned commit
while read -r name url branch pin; do
  [ -n "$name" ] || continue
  case " ${ONLY:-$name} " in *" $name "*) ;; *) continue ;; esac
  if [ ! -d "ref/$name/.git" ]; then
    echo "clone  $name"
    # --no-checkout: never fetch the default branch's blobs, only the pinned
    # tree's, at the checkout below.
    git clone --quiet --filter=blob:none --no-checkout "$url" "ref/$name"
  else
    git -C "ref/$name" fetch --quiet origin "$branch"
  fi
  if [ "${1:-}" = "--latest" ]; then
    git -C "ref/$name" checkout --quiet "$branch"
    git -C "ref/$name" merge --quiet --ff-only "origin/$branch"
  else
    git -C "ref/$name" checkout --quiet "$pin"
  fi
  echo "ready  $name $(git -C "ref/$name" rev-parse --short=10 HEAD)"
done <<'REFS'
dokploy https://github.com/Dokploy/dokploy.git    canary fe9ae2a7db
coolify https://github.com/coollabsio/coolify.git main   8cbc55b3ca
komodo  https://github.com/moghtech/komodo.git    main   780ac68b99
pier    https://github.com/joveptesg/Pier.git      main   cc613fb416
temps   https://github.com/gotempsh/temps.git     main   46aa31f3f1
ployer  https://github.com/nusendra/ployer.git    main   4fba4409f5
REFS
