#!/bin/sh
# Builds the bridge library for iOS (IPtProxy: lyrebird and Snowflake running
# inside the app, since iOS cannot launch a helper program) from a pinned
# upstream source into build/pt-ios/IPtProxy.xcframework.
# iOS 用の偽装ブリッジのライブラリ（IPtProxy。iOS は別のプログラムを起動できないので、
# lyrebird と Snowflake をアプリの中で動かす）を、版を固定した上流のソースから
# build/pt-ios/IPtProxy.xcframework へビルドする。
set -eu

ROOT=$(cd "$(dirname "$0")/.." && pwd)
OUT="$ROOT/build/pt-ios"
SRC="$OUT/src"
LICENSES="$OUT/licenses"
FRAMEWORK="$OUT/IPtProxy.xcframework"

UPSTREAM=https://github.com/tladesignz/IPtProxy.git
TAG=5.1.0
COMMIT=c1467ed5246799c51e69dc783b85304c956b0c34
DNSTT_COMMIT=e111260cbc953a1ece12cf34df64adbe08b1c6d9

# Go modules the commit's go.mod and go.sum pin. lyrebird is the commit of
# lyrebird-0.8.1, the version tools/build-pt.sh builds for Android.
# コミットの go.mod と go.sum が固定する Go モジュール。lyrebird は lyrebird-0.8.1 の
# コミットで、tools/build-pt.sh が Android 用にビルドする版と同じ。
TPO=gitlab.torproject.org/tpo/anti-censorship/pluggable-transports
LYREBIRD=v0.0.0-20260115133752-0b10edbb61e0
SNOWFLAKE=v2.11.0
GOPTLIB=v1.6.0
MOBILE=v0.0.0-20260120165949-40bd9ace6ce4

IOS_MIN=17.0
TARGETS=ios/arm64,iossimulator/arm64

# Go records in the library the folder its modules were built from, so the
# build must not run under the home folder (user name). Fixed, so that the
# output is the same on every run.
# Go は、モジュールをビルドしたフォルダーの場所をライブラリーに記録する。そのため、
# ホームの下（利用者名が入る）ではビルドしない。場所を固定して、毎回同じ出力にする。
WORK=/tmp/iptproxy-build

# Own GOPATH: nothing is installed outside build/. No toolchain download, no
# edits to go.mod, and no revision of this repository in the binary.
# 専用の GOPATH。build/ の外には何も入れない。ツールチェーンを取得しない。go.mod を
# 書き換えない。このリポジトリーの版をバイナリーに入れない。
export GOPATH="$OUT/gopath"
export GOTOOLCHAIN=local
export GOFLAGS="-mod=readonly -buildvcs=false"
export PATH="$GOPATH/bin:$PATH"
# Apple's archive tools then write no timestamp: same output on every run.
# Apple のアーカイブのツールが時刻を書かなくなる。毎回同じ出力になる。
export ZERO_AR_DATE=1

# directory, commit its HEAD must be, with no local change
# フォルダー、HEAD であるはずのコミット。手元の変更も認めない
verify() {
    dir=$1
    commit=$2

    found=$(git -C "$dir" rev-parse HEAD)
    if [ "$found" != "$commit" ]; then
        echo "$dir: expected $commit, found $found" >&2
        exit 1
    fi
    if [ -n "$(git -C "$dir" status --porcelain)" ]; then
        echo "$dir: has local changes" >&2
        exit 1
    fi
}

fetch() {
    if [ ! -d "$SRC" ]; then
        # Sparse: the repository also carries prebuilt frameworks (about
        # 120 MB), which must not be used.
        # 一部だけを取り出す。リポジトリーにはビルド済みのフレームワーク（約 120 MB）も
        # 入っているが、それは使わない。
        git clone -q --depth 1 --branch "$TAG" --filter=blob:none --no-checkout \
            "$UPSTREAM" "$SRC"
        git -C "$SRC" sparse-checkout set --no-cone \
            /IPtProxy.go/ /LICENSE /.gitmodules /dnstt
        git -C "$SRC" checkout -q "$TAG"
        git -C "$SRC" submodule -q update --init --depth 1 dnstt
    fi
    verify "$SRC" "$COMMIT"
    verify "$SRC/dnstt" "$DNSTT_COMMIT"
}

# The build runs on a copy, so that the checked source stays untouched.
# ビルドは写しで行う。照合したソースには手を加えない。
prepare() {
    # mkdir without -p: stops if someone else put the folder back.
    # mkdir に -p を付けない。他者がフォルダーを作り直していたら止まる。
    rm -rf "$WORK"
    mkdir -m 700 "$WORK"
    mkdir "$WORK/dnstt"
    cp -R "$SRC/IPtProxy.go" "$WORK/"
    git -C "$SRC/dnstt" archive HEAD | tar -x -C "$WORK/dnstt"

    # The Snowflake volunteer proxy (serving other people) is not used by the
    # app; without this file the library is about 8 MB smaller.
    # Snowflake の中継の提供（他人の通信を運ぶ側）は、アプリで使わない。このファイルを
    # 外すと、ライブラリーが約 8 MB 小さくなる。
    rm "$WORK/IPtProxy.go/kindness.go"
}

# module, version go.mod must select
# モジュール、go.mod が選ぶはずの版
pinned() {
    module=$1
    version=$2

    found=$(go list -m -f '{{.Version}}' "$module")
    if [ "$found" != "$version" ]; then
        echo "$module: expected $version, found $found" >&2
        exit 1
    fi
}

modules() {
    cd "$WORK/IPtProxy.go"

    # Downloads are checked against the go.sum of the pinned commit.
    # 取得したものは、固定したコミットの go.sum と照合される。
    go mod download
    go mod verify

    pinned "$TPO/lyrebird" "$LYREBIRD"
    pinned "$TPO/snowflake/v2" "$SNOWFLAKE"
    pinned "$TPO/goptlib" "$GOPTLIB"
    pinned golang.org/x/mobile "$MOBILE"
}

build() {
    cd "$WORK/IPtProxy.go"

    # gomobile and gobind at the version go.mod pins. Upstream's build.sh takes
    # @latest, and "gomobile init" would too, so neither is run.
    # gomobile と gobind は、go.mod が固定する版を使う。上流の build.sh と
    # "gomobile init" は @latest を取るので、どちらも実行しない。
    GOBIN="$GOPATH/bin" go install \
        golang.org/x/mobile/cmd/gomobile golang.org/x/mobile/cmd/gobind

    # Flags as in upstream's build.sh, plus -buildid= (the ID differs on every
    # run). -s -w: no symbol table, no DWARF. checklinkname=0: a dependency
    # (anet) reaches into Go's net package.
    # フラグは上流の build.sh と同じで、-buildid= を足す（ID は実行のたびに変わる）。
    # -s -w: シンボル表と DWARF を入れない。checklinkname=0: 依存先（anet）が Go の
    # net の内部を参照する。
    rm -rf "$FRAMEWORK"
    gomobile bind -target="$TARGETS" -iosversion="$IOS_MIN" -trimpath \
        -tags=netcgo -ldflags="-s -w -buildid= -checklinkname=0" -o "$FRAMEWORK" .
}

check() {
    for slice in "$FRAMEWORK"/*/IPtProxy.framework; do
        if strings -a "$slice/IPtProxy" | grep -q "$HOME"; then
            echo "$slice: contains the home folder's path" >&2
            exit 1
        fi

        # gomobile writes 100.0, which the App Store refuses if the framework
        # is ever embedded.
        # gomobile は 100.0 と書く。フレームワークを同梱すると App Store に拒まれる。
        plutil -replace MinimumOSVersion -string "$IOS_MIN" "$slice/Info.plist"
    done
}

# The licence files of every module linked into the library, for the notice
# the app must show.
# ライブラリーに入る全モジュールのライセンスのファイルを集める。アプリでの表示に使う。
licenses() {
    cd "$WORK/IPtProxy.go"

    rm -rf "$LICENSES"
    mkdir -p "$LICENSES/IPtProxy@$TAG" "$LICENSES/go"
    cp "$SRC/LICENSE" "$LICENSES/IPtProxy@$TAG/"

    # Go's own licence (its runtime is linked in). Homebrew keeps the file one
    # folder above GOROOT.
    # Go 自身のライセンス（ランタイムが入る）。Homebrew は GOROOT の 1 つ上に置く。
    goroot=$(go env GOROOT)
    for file in "$goroot/LICENSE" "$goroot/../LICENSE"; do
        if [ -f "$file" ]; then
            cp "$file" "$LICENSES/go/"
        fi
    done

    GOOS=ios GOARCH=arm64 CGO_ENABLED=1 go list -deps -tags=netcgo \
        -f '{{with .Module}}{{if .Version}}{{.Path}}@{{.Version}} {{.Dir}}{{end}}{{end}}' \
        . golang.org/x/mobile/bind | sort -u | while read -r module dir; do
        to="$LICENSES/$(echo "$module" | tr / _)"
        mkdir -p "$to"
        find "$dir" -maxdepth 1 -type f \( -iname 'LICEN[CS]E*' -o -iname 'COPYING*' \
            -o -iname 'NOTICE*' -o -iname 'COPYRIGHT*' -o -iname 'PATENTS*' \) \
            -exec cp {} "$to/" \;
        chmod -R u+w "$to"
    done
}

mkdir -p "$OUT"
fetch
trap 'rm -rf "$WORK"' EXIT
prepare
modules
build
check
licenses
ls -l "$FRAMEWORK"/*/IPtProxy.framework/IPtProxy
