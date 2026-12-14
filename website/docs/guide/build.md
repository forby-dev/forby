# Build from source

Install Rust 1.100.1 or a compatible newer toolchain, Cargo, modern Git and native GPUI dependencies.

~~~bash
git clone https://github.com/forby-dev/forby.git
cd forby
cargo build --locked --release --bin forby
~~~

The binary alone is not a complete distribution: it needs a matching Xray Core binary and geodata in the expected xray/ directory alongside the executable or in macOS application resources.

See [packaging scripts](https://github.com/forby-dev/forby/tree/main/packaging) and the [release workflow](https://github.com/forby-dev/forby/blob/main/.github/workflows/release.yml).

## Documentation

~~~bash
cd website
npm install
npm run dev
~~~
