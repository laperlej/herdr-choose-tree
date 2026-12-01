# Releasing

The same process as [zellij-choose-tree](https://github.com/laperlej/zellij-choose-tree),
with one difference: herdr installs the plugin from source and the build step downloads
the binary, so the version lives in three places that must agree.

## Versioning

Tags are `vMAJOR.MINOR.PATCH` and are the source of truth.

Bump `version` in both `herdr-plugin.toml` and `Cargo.toml` to match the tag.
`scripts/install.sh` downloads `v<herdr-plugin.toml version>` and checks that the binary
reports the same version (`--version`, from `Cargo.toml`). The workflow refuses a tag that
disagrees with either file.

A new config key or user-visible behaviour is a minor bump. Bug fixes and build changes
are a patch bump.

## Cutting a release

Local `main` is held by the bare repo, so use a fresh worktree rather than switching
branches in an existing one.

```sh
git -C .bare worktree add ../release-X.Y.Z -b release-X.Y.Z origin/main
cd ../release-X.Y.Z

# bump both manifests, then let the build rewrite Cargo.lock's own entry
$EDITOR herdr-plugin.toml Cargo.toml
cargo build --release

git add herdr-plugin.toml Cargo.toml Cargo.lock
git commit -m "version bump"
git push origin HEAD:main

gh release create vX.Y.Z --target main --title vX.Y.Z --generate-notes
```

Then confirm the workflow attached the assets:

```sh
gh run watch
gh release view vX.Y.Z --json assets -q '.assets[] | "\(.name) \(.size) \(.state)"'
```

Expect five assets, all `uploaded`: four `herdr-choose-tree-<os>-<arch>` binaries and
`SHA256SUMS`.

Until the workflow finishes, `herdr plugin install` finds no binary and builds from
source, so check the assets before announcing the release.

## Two ways to publish a release with no assets

`.github/workflows/release.yml` triggers on `release: published` and uploads with a step
guarded by `startsWith(github.ref, 'refs/tags/')`. Both halves matter:

- **Creating the release as a draft.** The `published` event never fires, so the
  workflow does not run at all and the release sits there with no assets.
- **Running the workflow via `workflow_dispatch`.** `github.ref` is then a branch, so
  the builds succeed, the upload step is skipped, and the run still reports success.

Neither failure announces itself. Check the asset list after every release.

The second one is also the dry run: before tagging, run the workflow by hand to build
every target and the checksums without publishing anything:

```sh
gh workflow run release.yml --ref main
gh run watch
```
