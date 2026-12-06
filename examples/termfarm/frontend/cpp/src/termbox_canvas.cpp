#include "termbox_session.hpp"

#include "termbox2.h"

#include "app.hpp"

namespace termfarm {

namespace {

class TermboxCanvas final : public Canvas {
public:
    int width() const override { return tb_width(); }
    int height() const override { return tb_height(); }

    int char_width(char32_t ch) const override {
        int w = tb_wcwidth(static_cast<uint32_t>(ch));
        return w < 0 ? 1 : w;
    }

    void put(int x, int y, char32_t ch, Style style) override {
        tb_set_cell(x, y, static_cast<uint32_t>(ch), attributes(style.fg, style.bold), attributes(style.bg, false));
    }

private:
    static uintattr_t attributes(Color color, bool bold) {
        uintattr_t value = 0;
        switch (color) {
        case Color::Default: value = TB_DEFAULT; break;
        case Color::Black: value = TB_BLACK; break;
        case Color::Red: value = TB_RED; break;
        case Color::Green: value = TB_GREEN; break;
        case Color::Yellow: value = TB_YELLOW; break;
        case Color::Blue: value = TB_BLUE; break;
        case Color::Magenta: value = TB_MAGENTA; break;
        case Color::Cyan: value = TB_CYAN; break;
        case Color::Gray: value = TB_WHITE; break;
        case Color::DarkGray: value = TB_BLACK | TB_BRIGHT; break;
        case Color::LightRed: value = TB_RED | TB_BRIGHT; break;
        case Color::LightGreen: value = TB_GREEN | TB_BRIGHT; break;
        case Color::LightYellow: value = TB_YELLOW | TB_BRIGHT; break;
        case Color::LightBlue: value = TB_BLUE | TB_BRIGHT; break;
        case Color::LightMagenta: value = TB_MAGENTA | TB_BRIGHT; break;
        case Color::LightCyan: value = TB_CYAN | TB_BRIGHT; break;
        case Color::White: value = TB_WHITE | TB_BRIGHT; break;
        }
        if (bold) value |= TB_BOLD;
        return value;
    }
};

TermboxCanvas g_canvas;

} // namespace

bool TermboxSession::start(std::string& error) {
    int rc = tb_init();
    if (rc != TB_OK) {
        error = std::string("could not initialize the terminal: ") + tb_strerror(rc);
        return false;
    }
    started_ = true;
    tb_set_input_mode(TB_INPUT_ESC);
    tb_set_output_mode(TB_OUTPUT_NORMAL);
    tb_hide_cursor();
    return true;
}

TermboxSession::~TermboxSession() {
    if (started_) tb_shutdown();
}

Canvas& TermboxSession::canvas() { return g_canvas; }

void TermboxSession::present() { tb_present(); }

bool TermboxSession::poll_key(int timeout_ms, KeyEvent& out) {
    struct tb_event event;
    int rc = tb_peek_event(&event, timeout_ms);
    if (rc != TB_OK || event.type != TB_EVENT_KEY) return false;

    if (event.ch != 0) {
        out = KeyEvent::character(event.ch);
        return true;
    }
    switch (event.key) {
    case TB_KEY_CTRL_C: out = {KeyCode::CtrlC, 0}; return true;
    case TB_KEY_ESC: out = {KeyCode::Esc, 0}; return true;
    case TB_KEY_TAB: out = {KeyCode::Tab, 0}; return true;
    case TB_KEY_BACK_TAB: out = {KeyCode::BackTab, 0}; return true;
    case TB_KEY_SPACE: out = KeyEvent::character(U' '); return true;
    case TB_KEY_ARROW_LEFT: out = {KeyCode::Left, 0}; return true;
    case TB_KEY_ARROW_RIGHT: out = {KeyCode::Right, 0}; return true;
    case TB_KEY_F1: out = {KeyCode::F1, 0}; return true;
    case TB_KEY_F2: out = {KeyCode::F2, 0}; return true;
    case TB_KEY_F3: out = {KeyCode::F3, 0}; return true;
    case TB_KEY_F4: out = {KeyCode::F4, 0}; return true;
    default: return false;
    }
}

} // namespace termfarm
