// Runs the shim under AddressSanitizer and UBSan over short and odd inputs:
// every length from the shortest the Rust wrapper lets through, nine kinds of
// signal, three sample rates, and F0 edited the way the voice changer does
// (and beyond). See run.sh.
// 橋渡しを AddressSanitizer と UBSan の下で、短い入力・変な入力に対して動かす。
// Rust 側が通す最短の長さから、9 種類の信号、3 つの周波数、声の加工と同じ（および
// それ以上の）F0 の書き換えを試す。
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <vector>
extern "C" {
int sc_world_frames(int fs, int x_length, double frame_ms);
int sc_world_fft_size(int fs, double f0_floor);
void sc_world_harvest(const double *x, int x_length, int fs, double frame_ms, double f0_floor, double f0_ceil, double *times, double *f0);
void sc_world_analyze(const double *x, int x_length, int fs, const double *times, const double *f0, int frames, double f0_floor, int fft_size, double *envelope, double *aperiodicity);
void sc_world_synth(const double *f0, int frames, const double *envelope, const double *aperiodicity, int fft_size, double frame_ms, int fs, int y_length, double *y);
}
static unsigned long long s = 88172645463325252ULL;
static double rnd() { s ^= s << 13; s ^= s >> 7; s ^= s << 17; return (s >> 11) / 9007199254740992.0 * 2 - 1; }
static void fill(std::vector<double>& x, int kind, int fs) {
  for (size_t i = 0; i < x.size(); i++) {
    double t = (double)i / fs;
    switch (kind) {
      case 0: x[i] = 0; break;
      case 1: x[i] = rnd(); break;
      case 2: x[i] = sin(2 * M_PI * 100 * t); break;
      case 3: x[i] = sin(2 * M_PI * 790 * t); break;
      case 4: x[i] = (i / 40) % 2 ? 1.0 : -1.0; break;
      case 5: x[i] = 1.0; break;
      case 6: x[i] = i % 97 == 0 ? 1.0 : 0.0; break;
      case 7: x[i] = 1e-9 * rnd(); break;
      case 8: x[i] = sin(2 * M_PI * (60 + 400 * t) * t) * (i % 3000 < 2000); break;
    }
  }
}
int main(int argc, char** argv) {
  int rates[] = {16000, 8000, 48000};
  long runs = 0; int bad = 0;
  for (int fs : rates) {
    int hop = fs / 200; int min_len = 16 * hop;
    int fft = sc_world_fft_size(fs, 71.0); int width = fft / 2 + 1;
    for (int kind = 0; kind < 9; kind++) {
      for (int len = min_len; len < min_len + 6000; len += (len < min_len + 200 ? 1 : 211)) {
        std::vector<double> x(len); fill(x, kind, fs);
        int frames = sc_world_frames(fs, len, 5.0);
        std::vector<double> t(frames), f0(frames);
        sc_world_harvest(x.data(), len, fs, 5.0, 71.0, 800.0, t.data(), f0.data());
        if (frames != len / hop + 1) { printf("frames %d vs %d\n", frames, len / hop + 1); return 1; }
        for (int i = 0; i < frames; i++) if (!(f0[i] == 0 || (f0[i] > 30 && f0[i] < 1700)) || fabs(t[i] - i * 5.0 / 1000.0) > 1e-12) { if (bad++ < 5) printf("odd f0 %g t %g at %d (fs %d kind %d len %d)\n", f0[i], t[i], i, fs, kind, len); }
        std::vector<double> sp((size_t)frames * width), ap((size_t)frames * width);
        sc_world_analyze(x.data(), len, fs, t.data(), f0.data(), frames, 71.0, fft, sp.data(), ap.data());
        // Retune three ways: as is, monotone, extreme.
        for (int mode = 0; mode < 3; mode++) {
          std::vector<double> g(f0);
          for (auto& v : g) { if (mode == 1) v = 110; if (mode == 2) v = (rnd() > 0 ? fs / 2.0 - 1 : 0.5); }
          int ylen = len < frames * hop ? len : frames * hop; if (mode == 2) ylen = frames * hop + 1; if (ylen < 2) ylen = 2;
          std::vector<double> y(ylen);
          sc_world_synth(g.data(), frames, sp.data(), ap.data(), fft, 5.0, fs, ylen, y.data());
          for (double v : y) if (!std::isfinite(v)) { if (bad++ < 5) printf("non-finite y (fs %d kind %d len %d mode %d)\n", fs, kind, len, mode); break; }
        }
        // A frame subset with padded neighbours, as the crate does.
        if (frames > 20) {
          int a = frames / 3, b = frames - 1;
          sc_world_analyze(x.data(), len, fs, t.data() + a, f0.data() + a, b - a, 71.0, fft, sp.data(), ap.data());
        }
        runs++;
      }
    }
  }
  printf("runs %ld, findings %d\n", runs, bad);
  return 0;
}
