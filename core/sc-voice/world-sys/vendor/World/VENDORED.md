# WORLD, vendored

Source: <https://github.com/mmorise/World>, commit
`c794856b537758a3d300757db2e5e31685a822c2` (2026-10-09). Unmodified.

Only the files the voice changer needs are here: Harvest (F0), CheapTrick
(spectral envelope), D4C (aperiodicity), Synthesis, and what they include.
Left out: DIO, StoneMask, the codec and the real-time synthesiser.

To update: copy the same files from a newer commit, refresh the hashes below
and the commit in `core/sc-voice/licenses/README.md`, and run the tests and
`core/sc-voice/eval/evaluate.py`.

取り込んだのは、声の加工に要るファイルだけ（Harvest・CheapTrick・D4C・Synthesis と、
それらが読み込むもの）。変更はしていない。更新するときは、新しいコミットから同じ
ファイルを写し、下のハッシュと `core/sc-voice/licenses/README.md` のコミットを直し、
試験と `core/sc-voice/eval/evaluate.py` を動かす。

SHA-256:

```
6481ea68ebc3a90151852cea8a2efbf1bf6683e823b737847ce57a69f7cbe00b  src/cheaptrick.cpp
ef4a982d103bfd4c0efe6f1e6fa1192809e07ac39289f29951f3d95f1af8ca51  src/common.cpp
a988f6154b5c3332a17f2153a1e32afb04e798d57fa99ed08670c6a64e0ad28a  src/d4c.cpp
7a580cc02a0b040bf39de9a841f18b527a711093309ef408c08271abed6eec62  src/fft.cpp
e9e80047a9d9ed3ff8521b966985c0b912ac09415565da1cc821319dc454975e  src/harvest.cpp
250d4cdc31b64cb3bda3a0c988d3853a09e66dd85f15f167161948d938662a4c  src/matlabfunctions.cpp
9888973e28f2194a0eb9807e18e36680f3d912bef3ddf174dc640fedc4e08b4c  src/synthesis.cpp
90acc1f7cbb692cccee2467ebe1c9d5499d92deaad7fd3c04416edf29f6c261d  src/world/cheaptrick.h
7a761e7d92a3dff74141f73a0bb36ea7af543f314638e4d53be21dfd3d6924d1  src/world/common.h
ed3d3aec8d0e019db68b3845198bb2c87eedd1cd26a694a830bd57f4d26ba323  src/world/constantnumbers.h
c736bb57d4b07ed74d8a56fb8302b6de0d5b21d4b5845fe115293aff9b71b55f  src/world/d4c.h
ac321b81dea5e8118933ecc66d2d9cbfb7721da52892a64d8a4f2e18a65829d6  src/world/fft.h
1ab55206a28236b96e8bdd0f18ddd0ec45ad874217b876ab4a9a2699619e3de2  src/world/harvest.h
6d5417f864a4a4d95b470e72e3cb0114e8c96ba33cc189341e83a9f345e664f0  src/world/macrodefinitions.h
192a6be8cf749c147a7b5119b14ad50c5ddbddba9d6c810fbdf64f0dd7dc2af4  src/world/matlabfunctions.h
3905ef8d0f77a4d3081a3ec11cc81f61e0c0b8db42ce37db1d6a76d5a5096e44  src/world/synthesis.h
6921ef0a65a931509b4055075fd847d7257c4094609075dd0615e8e997215f7e  LICENSE.txt
```
