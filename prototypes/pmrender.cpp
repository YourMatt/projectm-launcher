// pmrender: headless libprojectM 3 renderer.
// usage: pmrender <preset.milk> <audio.f32le (stereo 44100)> <out|-|none> W H FPS SECONDS
// Writes raw RGBA frames (bottom-up) to a file or stdout ("-"); "none" renders without output.
// Timing summary and per-frame CPU/GPU stats (first second skipped) go to stderr.
// build: g++ -O2 -rdynamic -o pmrender pmrender.cpp $(pkg-config --cflags --libs libprojectM) -lEGL -lGL
#include <EGL/egl.h>
#include <EGL/eglext.h>
#define GL_GLEXT_PROTOTYPES
#include <GL/gl.h>
#include <GL/glext.h>
#include <libprojectM/projectM.hpp>
#include <sys/time.h>
#include <unistd.h>
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <cstdlib>
#include <ctime>
#include <string>
#include <vector>

// ---- Virtual clock: libprojectM animates by wall time; we advance it per frame.
static double g_vtime = 1000.0;  // seconds
extern "C" int gettimeofday(struct timeval *tv, void *) {
    tv->tv_sec = (time_t)g_vtime;
    tv->tv_usec = (suseconds_t)((g_vtime - (double)tv->tv_sec) * 1e6);
    return 0;
}
namespace std { namespace chrono { inline namespace _V2 {
system_clock::time_point system_clock::now() noexcept {
    return time_point(duration((rep)(g_vtime * 1e9)));
}
}}}

static double wall() {
    timespec ts; clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec + ts.tv_nsec * 1e-9;
}
static double cpuThread() {
    timespec ts; clock_gettime(CLOCK_THREAD_CPUTIME_ID, &ts);
    return ts.tv_sec + ts.tv_nsec * 1e-9;
}
static void stats(const char *name, std::vector<double> v) {
    if (v.empty()) return;
    double sum = 0; for (double x : v) sum += x;
    std::sort(v.begin(), v.end());
    fprintf(stderr, "STAT %s avg=%.2f p95=%.2f max=%.2f\n", name, sum / v.size(),
            v[(size_t)(v.size() * 0.95)], v.back());
}

int main(int argc, char **argv) {
    if (argc < 8) { fprintf(stderr, "usage: pmrender preset audio.f32 out|-|none W H FPS SECONDS\n"); return 2; }
    const char *preset = argv[1], *audio = argv[2], *out = argv[3];
    int W = atoi(argv[4]), H = atoi(argv[5]), FPS = atoi(argv[6]);
    double SECS = atof(argv[7]);
    double t0 = wall();
    // libprojectM prints to stdout; keep frames on their own fd and send stdout to stderr.
    int frameFd = dup(1); dup2(2, 1);

    // ---- EGL surfaceless display + pbuffer, desktop GL 3.3 core
    auto getPlat = (PFNEGLGETPLATFORMDISPLAYEXTPROC)eglGetProcAddress("eglGetPlatformDisplayEXT");
    EGLDisplay dpy = getPlat(EGL_PLATFORM_SURFACELESS_MESA, EGL_DEFAULT_DISPLAY, nullptr);
    if (!eglInitialize(dpy, nullptr, nullptr)) { fprintf(stderr, "eglInitialize failed\n"); return 1; }
    EGLint cfgAttr[] = {EGL_SURFACE_TYPE, EGL_PBUFFER_BIT, EGL_RENDERABLE_TYPE, EGL_OPENGL_BIT,
                        EGL_RED_SIZE, 8, EGL_GREEN_SIZE, 8, EGL_BLUE_SIZE, 8, EGL_ALPHA_SIZE, 8,
                        EGL_DEPTH_SIZE, 24, EGL_NONE};
    EGLConfig cfg; EGLint n;
    if (!eglChooseConfig(dpy, cfgAttr, &cfg, 1, &n) || n < 1) { fprintf(stderr, "no config\n"); return 1; }
    EGLint pbAttr[] = {EGL_WIDTH, W, EGL_HEIGHT, H, EGL_NONE};
    EGLSurface surf = eglCreatePbufferSurface(dpy, cfg, pbAttr);
    eglBindAPI(EGL_OPENGL_API);
    EGLint ctxAttr[] = {EGL_CONTEXT_MAJOR_VERSION, 3, EGL_CONTEXT_MINOR_VERSION, 3,
                        EGL_CONTEXT_OPENGL_PROFILE_MASK, EGL_CONTEXT_OPENGL_CORE_PROFILE_BIT, EGL_NONE};
    EGLContext ctx = eglCreateContext(dpy, cfg, EGL_NO_CONTEXT, ctxAttr);
    if (!ctx || !eglMakeCurrent(dpy, surf, surf, ctx)) { fprintf(stderr, "context failed\n"); return 1; }
    fprintf(stderr, "GL: %s | %s\n", glGetString(GL_RENDERER), glGetString(GL_VERSION));

    // ---- projectM: one locked preset, no transitions or hard cuts
    projectM::Settings s{};
    s.meshX = 48; s.meshY = 36; s.fps = FPS; s.textureSize = 512;
    s.windowWidth = W; s.windowHeight = H;
    s.presetURL = "/nonexistent";
    s.titleFontURL = "/usr/share/fonts/truetype/ttf-bitstream-vera/Vera.ttf";
    s.menuFontURL = "/usr/share/fonts/truetype/ttf-bitstream-vera/VeraMono.ttf";
    s.datadir = "/usr/share/projectM";
    s.smoothPresetDuration = 0; s.presetDuration = 100000;
    s.hardcutEnabled = false; s.hardcutDuration = 100000; s.hardcutSensitivity = 100;
    s.beatSensitivity = 1.0f; s.aspectCorrection = true; s.easterEgg = 0;
    s.shuffleEnabled = false; s.softCutRatingsEnabled = false;
    projectM pm(s, projectM::FLAG_DISABLE_PLAYLIST_LOAD);
    pm.projectM_resetGL(W, H);
    RatingList r; r.push_back(3); r.push_back(3);
    pm.addPresetURL(preset, "p", r);
    pm.selectPreset(0, true);
    pm.setPresetLock(true);
    double tInit = wall();

    // ---- audio
    FILE *af = fopen(audio, "rb");
    if (!af) { perror(audio); return 1; }
    std::vector<float> pcm;
    { float buf[8192]; size_t k; while ((k = fread(buf, sizeof(float), 8192, af)) > 0) pcm.insert(pcm.end(), buf, buf + k); }
    fclose(af);
    const int RATE = 44100;
    size_t frames = pcm.size() / 2;

    bool noOut = std::string(out) == "none";
    FILE *of = noOut ? nullptr : (out[0] == '-' && !out[1]) ? fdopen(frameFd, "wb") : fopen(out, "wb");
    GLuint q[2]; glGenQueries(2, q);
    std::vector<double> cpuMs, gpuMs, wallMs;
    const int WARMUP = FPS;  // ignore first second (preset load, shader compile)
    std::vector<unsigned char> px((size_t)W * H * 4);
    int total = (int)(SECS * FPS);
    double renderT = 0, readT = 0;
    size_t pos = 0;
    for (int f = 0; f < total; f++) {
        size_t want = (size_t)((double)(f + 1) * RATE / FPS) - pos;
        if (pos + want > frames) want = frames > pos ? frames - pos : 0;
        if (want) pm.pcm()->addPCMfloat_2ch(&pcm[pos * 2], (int)want);
        pos += want;
        g_vtime += 1.0 / FPS;
        double a = wall(), ca = cpuThread();
        glQueryCounter(q[0], GL_TIMESTAMP);
        pm.renderFrame();
        glQueryCounter(q[1], GL_TIMESTAMP);
        double cb = cpuThread();
        glFinish();
        double b = wall();
        GLuint64 g0, g1;
        glGetQueryObjectui64v(q[0], GL_QUERY_RESULT, &g0);
        glGetQueryObjectui64v(q[1], GL_QUERY_RESULT, &g1);
        if (f >= WARMUP) {
            cpuMs.push_back((cb - ca) * 1000);
            if (g1 >= g0 && g1 - g0 < 10000000000ULL) gpuMs.push_back((g1 - g0) / 1e6);  // skip bogus timer reads
            wallMs.push_back((b - a) * 1000);
        }
        if (!noOut) {
            // libprojectM may leave an internal FBO bound for reading; the final image is in the
            // default framebuffer. (Fixed 2026-12-16: earlier clips read the internal buffer.)
            GLint readFb = 0; glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &readFb);
            if (f == 0 && readFb != 0) fprintf(stderr, "NOTE read framebuffer after render was %d, not 0\n", readFb);
            glBindFramebuffer(GL_READ_FRAMEBUFFER, 0);
            glReadPixels(0, 0, W, H, GL_RGBA, GL_UNSIGNED_BYTE, px.data());
            fwrite(px.data(), 1, px.size(), of);
        }
        readT += wall() - b;
        renderT += b - a;
    }
    if (of) fclose(of);
    stats("cpu_ms", cpuMs); stats("gpu_ms", gpuMs); stats("frame_ms", wallMs);
    double tEnd = wall();
    fprintf(stderr, "init %.2fs | %d frames: render %.2fs (%.1f ms/frame) readback+write %.2fs | total %.2fs | %.1fx realtime\n",
            tInit - t0, total, renderT, renderT * 1000 / total, readT, tEnd - t0, SECS / (tEnd - t0));
    return 0;
}
