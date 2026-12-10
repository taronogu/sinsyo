// Flat C entry points over WORLD, so Rust passes plain arrays and no structs.
// WORLD への平らな C の入口。Rust からは配列だけを渡し、構造体を渡さない。
//
// Every matrix is row-major: `frames` rows of `fft_size / 2 + 1` values.
// 行列はすべて行優先で、1 行が fft_size / 2 + 1 個、frames 行。

#include "world/cheaptrick.h"
#include "world/d4c.h"
#include "world/harvest.h"
#include "world/synthesis.h"

namespace {

// WORLD wants one pointer per row. 行ごとのポインタを作る。
template <typename T>
T **Rows(T *flat, int frames, int width) {
  T **rows = new T *[frames];
  for (int i = 0; i < frames; ++i) rows[i] = flat + static_cast<long>(i) * width;
  return rows;
}

}  // namespace

extern "C" {

int sc_world_frames(int fs, int x_length, double frame_ms) {
  return GetSamplesForHarvest(fs, x_length, frame_ms);
}

int sc_world_fft_size(int fs, double f0_floor) {
  CheapTrickOption option;
  InitializeCheapTrickOption(fs, &option);
  option.f0_floor = f0_floor;
  return GetFFTSizeForCheapTrick(fs, &option);
}

// `times` and `f0` hold sc_world_frames() values.
// times と f0 は sc_world_frames() 個。
void sc_world_harvest(const double *x, int x_length, int fs, double frame_ms,
                      double f0_floor, double f0_ceil, double *times,
                      double *f0) {
  HarvestOption option;
  InitializeHarvestOption(&option);
  option.frame_period = frame_ms;
  option.f0_floor = f0_floor;
  option.f0_ceil = f0_ceil;
  Harvest(x, x_length, fs, &option, times, f0);
}

// Envelope and aperiodicity of the given frames. 指定フレームの包絡と非周期性。
void sc_world_analyze(const double *x, int x_length, int fs,
                      const double *times, const double *f0, int frames,
                      double f0_floor, int fft_size, double *envelope,
                      double *aperiodicity) {
  int width = fft_size / 2 + 1;
  double **envelope_rows = Rows(envelope, frames, width);
  double **aperiodicity_rows = Rows(aperiodicity, frames, width);

  CheapTrickOption cheaptrick;
  InitializeCheapTrickOption(fs, &cheaptrick);
  cheaptrick.f0_floor = f0_floor;
  cheaptrick.fft_size = fft_size;
  CheapTrick(x, x_length, fs, times, f0, frames, &cheaptrick, envelope_rows);

  D4COption d4c;
  InitializeD4COption(&d4c);
  D4C(x, x_length, fs, times, f0, frames, fft_size, &d4c, aperiodicity_rows);

  delete[] envelope_rows;
  delete[] aperiodicity_rows;
}

void sc_world_synth(const double *f0, int frames, const double *envelope,
                    const double *aperiodicity, int fft_size, double frame_ms,
                    int fs, int y_length, double *y) {
  int width = fft_size / 2 + 1;
  const double **envelope_rows = Rows(envelope, frames, width);
  const double **aperiodicity_rows = Rows(aperiodicity, frames, width);

  Synthesis(f0, frames, envelope_rows, aperiodicity_rows, fft_size, frame_ms,
            fs, y_length, y);

  delete[] envelope_rows;
  delete[] aperiodicity_rows;
}

}  // extern "C"
