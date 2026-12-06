#pragma once

#include "canvas.hpp"

namespace termfarm {

struct KeyEvent;

// Presents a Canvas on the terminal with termbox2 (POSIX terminals only).
class TermboxSession {
public:
    // Initializes the terminal. Returns false (with `error` set) when it cannot.
    bool start(std::string& error);
    ~TermboxSession();

    // The canvas of the back buffer. Call present() after drawing.
    Canvas& canvas();
    void present();

    // Waits up to `timeout_ms` for a key press; returns false on timeout or for non-key events.
    bool poll_key(int timeout_ms, KeyEvent& out);

private:
    bool started_ = false;
};

} // namespace termfarm
