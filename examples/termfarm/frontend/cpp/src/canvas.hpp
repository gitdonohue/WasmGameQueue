#pragma once

// A tiny cell-based drawing layer. The UI draws onto a Canvas; the termbox2 backend presents it on a
// terminal, and TextCanvas renders it to plain text (headless frames and tests).

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace termfarm {

enum class Color : std::uint8_t {
    Default,
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    Gray,
    DarkGray,
    LightRed,
    LightGreen,
    LightYellow,
    LightBlue,
    LightMagenta,
    LightCyan,
    White,
};

struct Style {
    Color fg = Color::Default;
    Color bg = Color::Default;
    bool bold = false;

    Style with_fg(Color c) const {
        Style s = *this;
        s.fg = c;
        return s;
    }
    Style with_bg(Color c) const {
        Style s = *this;
        s.bg = c;
        return s;
    }
    Style with_bold() const {
        Style s = *this;
        s.bold = true;
        return s;
    }
    bool operator==(const Style&) const = default;
};

struct Rect {
    int x = 0, y = 0, w = 0, h = 0;

    bool empty() const { return w <= 0 || h <= 0; }
    Rect inner(int margin_x, int margin_y) const {
        return {x + margin_x, y + margin_y, w - 2 * margin_x, h - 2 * margin_y};
    }
    bool operator==(const Rect&) const = default;
};

// Splits `area` into rows/columns. A positive entry is a fixed size, 0 or less takes an equal share of
// whatever remains (a "fill").
std::vector<Rect> split_vertical(Rect area, const std::vector<int>& sizes);
std::vector<Rect> split_horizontal(Rect area, const std::vector<int>& sizes);

class Canvas {
public:
    virtual ~Canvas() = default;

    virtual int width() const = 0;
    virtual int height() const = 0;
    // Draws one codepoint in the cell (x, y). A wide codepoint occupies the next cell too, which the caller leaves alone.
    virtual void put(int x, int y, char32_t ch, Style style) = 0;
    // The number of terminal cells a codepoint occupies (0, 1 or 2).
    virtual int char_width(char32_t ch) const;

    Rect bounds() const { return {0, 0, width(), height()}; }
};

// Decodes UTF-8 (invalid bytes become U+FFFD).
std::u32string decode_utf8(std::string_view text);
std::string encode_utf8(std::u32string_view text);

// Default width table: combining marks and joiners 0, wide CJK and emoji 2, everything else 1.
int default_char_width(char32_t ch);

// The terminal cells `text` occupies.
int text_width(const Canvas& canvas, std::string_view text);

// Drawing primitives. Everything is clipped to `clip` and to the canvas.
void fill(Canvas& canvas, Rect area, Style style);
// Prints one line, returning the cells used.
int print(Canvas& canvas, Rect clip, int x, int y, std::string_view text, Style style);
// Word-wraps text (newlines respected) into `area`, returning the lines drawn.
int paragraph(Canvas& canvas, Rect area, std::string_view text, Style style, bool wrap = true);
// A rounded border with an optional title; returns the inner rectangle.
Rect box(Canvas& canvas, Rect area, std::string_view title, Style border, Style title_style, int padding = 0);
// A progress bar with a centered label.
void gauge(Canvas& canvas, Rect area, double ratio, std::string_view label, Color filled, Color empty);

// A canvas rendered to text.
class TextCanvas final : public Canvas {
public:
    TextCanvas(int width, int height);

    int width() const override { return width_; }
    int height() const override { return height_; }
    void put(int x, int y, char32_t ch, Style style) override;

    // The grid as lines of UTF-8 text with trailing spaces removed.
    std::string to_string() const;
    std::string line(int y) const;
    Style style_at(int x, int y) const;

private:
    struct Cell {
        char32_t ch = U' ';
        Style style;
    };
    static constexpr char32_t kContinuation = 0xFFFFFFFFu;

    int width_, height_;
    std::vector<Cell> cells_;
};

} // namespace termfarm
