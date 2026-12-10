# Read by the build scripts: . tools/build-paths.sh, with ROOT set.
# Rust and C write the folder of every source file into what they build.
# Without these flags the builder's home folder, and so the account name,
# ships inside each library and program.
# ビルドのスクリプトが読み込む（ROOT を設定してから）。Rust と C は、ソースの場所を成果物に
# 書き込む。指定しないと、ビルドした人のホーム（アカウント名）が配布物に入る。
SC_RUSTFLAGS="--remap-path-prefix=$HOME/.cargo=/cargo --remap-path-prefix=$ROOT=/src"
SC_CFLAGS="-ffile-prefix-map=$HOME/.cargo=/cargo -ffile-prefix-map=$ROOT=/src"
