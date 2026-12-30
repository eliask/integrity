# Run text-inspect from PyPI or npm

Run `uvx text-inspect FILE` with uv, or `npx text-inspect FILE` with Node.js, to fetch and run the same `text-inspect` binary as the GitHub release archive for your platform. Nothing is published to PyPI or npm yet: this directory builds the packages, and the release workflow attaches them to a draft release. Installing them runs no package setup code; only `text-inspect` executes.

```sh
uvx text-inspect FILE
pipx run text-inspect FILE
npx text-inspect FILE
```

To fix the version, write `uvx text-inspect@0.1.0` or `npx text-inspect@0.1.0`.

Packages exist for Linux on x86_64 and arm64 (any distribution: the binary is static, with glibc linked in under the LGPL (see its notice in the archive), and needs no C library and Linux 3.2 or newer), for macOS on Intel (10.12 or newer) and Apple silicon (11 or newer), and for Windows on x64 (the binary carries its C runtime, so no Visual C++ redistributable is needed).

## Why installing runs no code

- **PyPI.** Each platform has one binary wheel, and there is no source distribution. A wheel installs by unzipping, so uv and pipx never build anything or run setup code. The wheel holds the binary as the `text-inspect` command and the license notices, nothing else.
- **npm.** `text-inspect` is a small JavaScript launcher. It lists one package per platform as optional dependencies, and npm installs only the one whose `os` and `cpu` fields match your machine. No package has install scripts, and nothing downloads at install time, so `npm install --ignore-scripts` works the same. The launcher runs the binary from that platform package and passes on its arguments and exit status.
- **Same bytes everywhere.** [build.py](build.py) copies the binary and notices out of the release archive unchanged and fails unless the executable in each package is byte-identical to the archive's.

## Verify a download

Each file the release workflow makes, archives and packages alike, has a GitHub artifact attestation: a signed record that names the repository, the workflow and the commit that built it, kept by GitHub and logged in Sigstore's public transparency log. Check one with the GitHub CLI:

```sh
gh attestation verify FILE --repo eliask/integrity
```

That works on any of these files, from the release page or from a registry, because the registries get the attested files unchanged:

- **GitHub release:** `text-inspect-vVERSION-TARGET.tar.gz`, the C library archives `text-policy-c-VERSION-TARGET.tar.gz`, the wheels and the npm tarballs. The `.sha256` beside each archive checks the download, not its origin.
- **PyPI:** PyPI also keeps its own attestation for each file uploaded through Trusted Publishing and shows it on the file's page. uv and pipx don't check either kind at install. To check a wheel before you run it:

  ```sh
  uvx pypi-attestations verify pypi --repository https://github.com/eliask/integrity \
      pypi:text_inspect-0.1.0-py3-none-manylinux_2_17_x86_64.manylinux2014_x86_64.musllinux_1_1_x86_64.whl
  ```

- **npm:** npm records provenance for each package published through Trusted Publishing, and the registry signs every package. `npx` checks neither. To check them, install into an empty directory and audit:

  ```sh
  npm install --ignore-scripts text-inspect@0.1.0
  npm audit signatures
  ```

  `npm pack text-inspect@0.1.0` downloads a registry tarball without installing it, for `gh attestation verify`.

## How the release builds them

[release.yml](../.github/workflows/release.yml) runs on a version tag. For each target it builds the binary, packs the archive, checks what the wheel tags promise (the Linux binaries are static glibc, the macOS binaries need no newer macOS than their tag, and the Windows binary imports only Windows' own DLLs), and then runs:

```sh
python3 -I packaging/build.py platform text-inspect-vVERSION-TARGET.tar.gz dist
```

That gives `text_inspect-VERSION-py3-none-TAGS.whl` and the platform's npm tarball. The launcher package comes from `python3 -I packaging/build.py main VERSION dist`. The workflow attests every file with `actions/attest-build-provenance` and attaches it to the draft release beside the archives. Publishing the draft publishes the archives and packages together.

Both outputs are byte-reproducible with the same zlib: anyone can rebuild the packages from a release archive and compare.

### The library packages

The same jobs build the `text-policy` Python package (the ctypes binding with its shared library) as one wheel per platform for PyPI, through [library-packages.sh](library-packages.sh). The wheels have no dependencies, and `pip install text-policy` selects the one for its platform:

- **`manylinux2014` (`x86_64`, `aarch64`; glibc 2.17):** RHEL 7 and 8, Amazon Linux 2, Ubuntu 18.04+, Debian 10+. Built with `cargo-zigbuild`, which links glibc 2.17, using the tool versions and hashes in [wheel-tools.txt](wheel-tools.txt).
- **`musllinux_1_2` (`x86_64`, `aarch64`):** Alpine 3.13+. Built in the pypa musllinux image, pinned by digest; `auditwheel` bundles `libgcc_s`, the unwinder that build links.
- **`macosx_10_12_x86_64`, `macosx_11_0_arm64`:** macOS 10.12+ (Intel) and 11+ (Apple silicon), built on the macOS jobs.
- **`win_amd64`:** Windows 10+ (x64), built on the Windows job with the C runtime linked in.

The job confirms each Linux tag with `auditwheel show`, checks the macOS minimum and the Windows imports, installs each wheel that the runner can load, and lists the library's editions through it. These wheels are attested and attached beside the others.

Two more packages hold what the [FFI guide](../text-policy-ffi/README.md) promises to C and JavaScript callers. [package-release.py](../scripts/package-release.py) assembles both, as it does for a local build, and passes only if each installs in a fresh directory and runs the guide's example with the output shown:

- **C, one per Linux CPU:** `text-policy-c-VERSION-TARGET.tar.gz` for `x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu`, with a `.sha256` beside it. It holds the header, the manylinux wheel's glibc 2.17 library under its SONAME `libtext_policy_ffi.so.1` with the link the linker takes, `example.c`, the guide and the licenses, and no static library. Each Linux job builds it with `python3 -I scripts/package-release.py c TARGET LIBRARY dist`, which also checks that the library needs only glibc 2.17 and runs the C contract checks against it under the sanitizers.
- **JavaScript, once:** `text-policy-VERSION.tgz`, the default module (`text-policy`) and the admission-only entry point (`text-policy/admit`), with their type declarations and four WebAssembly modules: each entry point's module twice, as a baseline build and as a build with WebAssembly SIMD, of which the loader fetches the one the engine supports. The `js` job builds it with `python3 -I scripts/package-release.py js WASM SIMD_WASM ADMIT_WASM ADMIT_SIMD_WASM dist`.

The `crates` job makes the Rust crates `bounded-unicode-VERSION.crate` and `text-policy-VERSION.crate` with `cargo package`, which builds each from its packaged files alone, and attests them. The same Cargo makes the same bytes on any machine, so the crates crates.io serves can be compared with the attested ones; package-release.py also installs them offline, as above.

Each job, and the Windows job in CI, also runs [check-layout.py](check-layout.py) on its own target: `text_policy.h` must compile as C11 and C++17 with warnings as errors, and its structs must have the offsets and sizes [layout.txt](../text-policy-ffi/abi/layout.txt) records, so a C caller sees the same layout on every platform. The Intel macOS probe runs under Rosetta 2.

### Publishing to PyPI, npm and crates.io (written, not enabled)

The three registries accept uploads from this workflow through Trusted Publishing: the registry trusts a short-lived OpenID Connect token that GitHub issues to the named workflow, so no long-lived token is stored anywhere. To enable it, set up the trusted publishers below, then add these jobs to `release.yml`. They take the files from the published release and check each file's attestation before uploading it, so a file swapped on the release page is never published.

- **PyPI:** add a pending trusted publisher for each of the projects `text-inspect` and `text-policy` (owner `eliask`, repository `integrity`, workflow `release.yml`, environment `pypi`). PyPI creates each project on its first upload. The upload action also makes PyPI's own attestations.
- **npm:** add a trusted publisher (repository `eliask/integrity`, workflow `release.yml`, environment `npm`) to each of the seven packages: `text-inspect`, its five platform packages and `text-policy`. npm's documentation doesn't say whether a new package can get a trusted publisher before its first publish; check that when setting up. npm records provenance only for public source repositories. Trusted Publishing needs npm 11.5.1 or newer.

```yaml
  pypi:
    needs: publish
    runs-on: ubuntu-24.04
    environment: pypi
    permissions:
      contents: read
      id-token: write
    steps:
      - name: Download and verify the wheels
        env:
          GH_TOKEN: ${{ github.token }}
        run: |
          gh release download "$TAG" --pattern '*.whl' --dir dist
          for file in dist/*.whl; do gh attestation verify "$file" --repo "$GH_REPO"; done
      - uses: pypa/gh-action-pypi-publish@7245906fb61fa33a13554f9d5fb856fe61758086 # v1.14.3

  npm:
    needs: publish
    runs-on: ubuntu-24.04
    environment: npm
    permissions:
      contents: read
      id-token: write
    steps:
      - uses: actions/setup-node@8fccf151e3ba8038c300f83b40c8fd1e94f9c5ce # v7.2.0
        with:
          node-version: 24
          registry-url: https://registry.npmjs.org
      - name: Download, verify and publish the platform packages, then the launcher
        env:
          GH_TOKEN: ${{ github.token }}
        run: |
          npm install --global npm@11.12.1
          gh release download "$TAG" --pattern '*.tgz' --dir npm
          for file in npm/*.tgz; do gh attestation verify "$file" --repo "$GH_REPO"; done
          launcher="npm/text-inspect-${TAG#v}.tgz"
          for file in npm/*.tgz; do
            if [[ "$file" != "$launcher" ]]; then npm publish "$file" --access public --provenance; fi
          done
          npm publish "$launcher" --access public --provenance
```

The platform packages and `text-policy` go first, so the launcher never names a version that is not there yet.

- **crates.io:** crates.io's Trusted Publishing works the same way, but at its launch a trusted publisher could be added only to a crate that already exists; check that when setting up. If it still holds, publish the first version from the tagged commit with an API token (`cargo publish --locked -p bounded-unicode -p text-policy`), then add a trusted publisher (repository `eliask/integrity`, workflow `release.yml`, environment `crates-io`) to both crates and revoke the token. crates.io keeps no build attestation, and `cargo publish` packs the crates again rather than uploading a file, so the job first requires its own packing to match the attested `.crate` files byte for byte. Pin `rust-lang/crates-io-auth-action` to the commit of its release when enabling it, as the other actions are.

```yaml
  crates-io:
    needs: publish
    runs-on: ubuntu-24.04
    environment: crates-io
    permissions:
      contents: read
      id-token: write
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7.0.1
        with:
          ref: ${{ github.sha }}
          persist-credentials: false
      - uses: rust-lang/crates-io-auth-action@v1
        id: auth
      - name: Compare the crates with the attested ones, then publish them
        env:
          GH_TOKEN: ${{ github.token }}
          CARGO_REGISTRY_TOKEN: ${{ steps.auth.outputs.token }}
        run: |
          rustup toolchain install "$RUST_VERSION" --profile minimal --no-self-update
          gh release download "$TAG" --pattern '*.crate' --dir attested
          for file in attested/*.crate; do gh attestation verify "$file" --repo "$GH_REPO"; done
          cargo "+$RUST_VERSION" package --locked -p bounded-unicode -p text-policy
          for file in attested/*.crate; do cmp "$file" "target/package/$(basename "$file")"; done
          cargo "+$RUST_VERSION" publish --locked -p bounded-unicode -p text-policy
```

## Build and test locally

```sh
uv run --offline --no-project python -I packaging/test.py target/debug/text-inspect
```

[test.py](test.py), which `scripts/gate.sh` runs, labels a binary with this machine's release target, builds the packages twice and requires identical bytes, and runs `text-inspect --version` through `uvx --from WHEEL` and through `npx` from the tarballs, with install scripts off and no registry. It needs uv and Node.js with npm, and no network.

## Still to decide

- The npm scope of the platform packages: `NPM_SCOPE` in [build.py](build.py) is the placeholder `@placeholder`.
- The registry names `text-inspect` on PyPI and npm, `text-policy` on PyPI, npm and crates.io and `bounded-unicode` on crates.io, and the accounts that own them.
- Whether `text-policy` on PyPI gets a source distribution. It has none: building one would compile the Rust library at install time, which the wheels exist to avoid, so a platform without a wheel cannot install it from PyPI.
