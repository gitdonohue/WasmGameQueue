#include "canvas.hpp"

#include <algorithm>
#include <cmath>

namespace termfarm {

// --- Layout --------------------------------------------------------------------------------------

namespace {

std::vector<int> resolve_sizes(int total, const std::vector<int>& sizes) {
    int fixed = 0, fills = 0;
    for (int s : sizes) {
        if (s > 0) {
            fixed += s;
        } else {
            ++fills;
        }
    }
    int remaining = std::max(0, total - fixed);
    std::vector<int> out;
    int fill_index = 0;
    for (int s : sizes) {
        if (s > 0) {
            out.push_back(s);
        } else {
            int share = remaining / fills;
            if (fill_index == fills - 1) share = remaining - share * (fills - 1);
            out.push_back(share);
            ++fill_index;
        }
    }
    // Fixed sizes that do not fit are squeezed from the end.
    int used = 0;
    for (int& s : out) {
        s = std::min(s, std::max(0, total - used));
        used += s;
    }
    return out;
}

} // namespace

std::vector<Rect> split_vertical(Rect area, const std::vector<int>& sizes) {
    std::vector<Rect> out;
    int y = area.y;
    for (int h : resolve_sizes(area.h, sizes)) {
        out.push_back({area.x, y, area.w, h});
        y += h;
    }
    return out;
}

std::vector<Rect> split_horizontal(Rect area, const std::vector<int>& sizes) {
    std::vector<Rect> out;
    int x = area.x;
    for (int w : resolve_sizes(area.w, sizes)) {
        out.push_back({x, area.y, w, area.h});
        x += w;
    }
    return out;
}

// --- Text ----------------------------------------------------------------------------------------

std::u32string decode_utf8(std::string_view text) {
    std::u32string out;
    for (std::size_t i = 0; i < text.size();) {
        unsigned char c = static_cast<unsigned char>(text[i]);
        std::size_t extra = c < 0x80 ? 0 : (c >> 5) == 0x6 ? 1 : (c >> 4) == 0xE ? 2 : (c >> 3) == 0x1E ? 3 : 99;
        if (extra == 99 || i + extra + 1 > text.size()) {
            out.push_back(U'\uFFFD');
            ++i;
            continue;
        }
        char32_t cp = extra == 0 ? c : extra == 1 ? (c & 0x1F) : extra == 2 ? (c & 0x0F) : (c & 0x07);
        bool valid = true;
        for (std::size_t k = 1; k <= extra; ++k) {
            unsigned char cc = static_cast<unsigned char>(text[i + k]);
            if ((cc & 0xC0) != 0x80) {
                valid = false;
                break;
            }
            cp = (cp << 6) | (cc & 0x3F);
        }
        if (!valid) {
            out.push_back(U'\uFFFD');
            ++i;
            continue;
        }
        out.push_back(cp);
        i += extra + 1;
    }
    return out;
}

std::string encode_utf8(std::u32string_view text) {
    std::string out;
    for (char32_t cp : text) {
        if (cp < 0x80) {
            out.push_back(static_cast<char>(cp));
        } else if (cp < 0x800) {
            out.push_back(static_cast<char>(0xC0 | (cp >> 6)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        } else if (cp < 0x10000) {
            out.push_back(static_cast<char>(0xE0 | (cp >> 12)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        } else {
            out.push_back(static_cast<char>(0xF0 | (cp >> 18)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 12) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        }
    }
    return out;
}

int default_char_width(char32_t ch) {
    struct Range {
        char32_t first, last;
    };
    static constexpr Range kZero[] = {{0x0300, 0x036F}, {0x200B, 0x200F}, {0x20D0, 0x20FF}, {0xFE00, 0xFE0F}};
    static constexpr Range kWide[] = {
        {0x1100, 0x115F},   {0x231A, 0x231B},   {0x23E9, 0x23EC},   {0x23F0, 0x23F0},   {0x23F3, 0x23F3},
        {0x25FD, 0x25FE},   {0x2614, 0x2615},   {0x2648, 0x2653},   {0x267F, 0x267F},   {0x2693, 0x2693},
        {0x26A1, 0x26A1},   {0x26AA, 0x26AB},   {0x26BD, 0x26BE},   {0x26C4, 0x26C5},   {0x26CE, 0x26CE},
        {0x26D4, 0x26D4},   {0x26EA, 0x26EA},   {0x26F2, 0x26F3},   {0x26F5, 0x26F5},   {0x26FA, 0x26FA},
        {0x26FD, 0x26FD},   {0x2705, 0x2705},   {0x270A, 0x270B},   {0x2728, 0x2728},   {0x274C, 0x274C},
        {0x274E, 0x274E},   {0x2753, 0x2755},   {0x2757, 0x2757},   {0x2795, 0x2797},   {0x27B0, 0x27B0},
        {0x27BF, 0x27BF},   {0x2B1B, 0x2B1C},   {0x2B50, 0x2B50},   {0x2B55, 0x2B55},   {0x2E80, 0x303E},
        {0x3041, 0x33FF},   {0x3400, 0x4DBF},   {0x4E00, 0x9FFF},   {0xA000, 0xA4CF},   {0xAC00, 0xD7A3},
        {0xF900, 0xFAFF},   {0xFE30, 0xFE6F},   {0xFF00, 0xFF60},   {0xFFE0, 0xFFE6},   {0x1F300, 0x1F64F},
        {0x1F680, 0x1F6FF}, {0x1F900, 0x1F9FF}, {0x1FA70, 0x1FAFF}, {0x20000, 0x3FFFD},
    };
    if (ch == 0) return 0;
    for (const Range& r : kZero) {
        if (ch >= r.first && ch <= r.last) return 0;
    }
    for (const Range& r : kWide) {
        if (ch >= r.first && ch <= r.last) return 2;
    }
    return 1;
}

int Canvas::char_width(char32_t ch) const { return default_char_width(ch); }

int text_width(const Canvas& canvas, std::string_view text) {
    int total = 0;
    for (char32_t ch : decode_utf8(text)) total += canvas.char_width(ch);
    return total;
}

// --- Drawing -------------------------------------------------------------------------------------

namespace {

Rect clip_to_canvas(const Canvas& canvas, Rect clip) {
    int x0 = std::max(clip.x, 0), y0 = std::max(clip.y, 0);
    int x1 = std::min(clip.x + clip.w, canvas.width()), y1 = std::min(clip.y + clip.h, canvas.height());
    return {x0, y0, std::max(0, x1 - x0), std::max(0, y1 - y0)};
}

std::vector<std::u32string> wrap_line(const Canvas& canvas, const std::u32string& line, int width) {
    std::vector<std::u32string> out;
    if (width <= 0) return out;

    std::u32string current;
    int current_width = 0;
    auto flush = [&] {
        out.push_back(current);
        current.clear();
        current_width = 0;
    };

    std::size_t i = 0;
    while (i < line.size()) {
        // One word plus the spaces that follow it.
        std::size_t start = i;
        while (i < line.size() && line[i] != U' ') ++i;
        std::u32string word = line.substr(start, i - start);
        std::size_t space_start = i;
        while (i < line.size() && line[i] == U' ') ++i;
        std::u32string spaces = line.substr(space_start, i - space_start);

        int word_width = 0;
        for (char32_t ch : word) word_width += canvas.char_width(ch);

        if (current_width > 0 && current_width + word_width > width) flush();
        if (word_width > width) {
            for (char32_t ch : word) {
                int w = canvas.char_width(ch);
                if (current_width + w > width) flush();
                current.push_back(ch);
                current_width += w;
            }
        } else {
            current += word;
            current_width += word_width;
        }
        if (current_width + static_cast<int>(spaces.size()) <= width) {
            current += spaces;
            current_width += static_cast<int>(spaces.size());
        }
    }
    flush();
    return out;
}

} // namespace

void fill(Canvas& canvas, Rect area, Style style) {
    Rect r = clip_to_canvas(canvas, area);
    for (int y = r.y; y < r.y + r.h; ++y) {
        for (int x = r.x; x < r.x + r.w; ++x) canvas.put(x, y, U' ', style);
    }
}

int print(Canvas& canvas, Rect clip, int x, int y, std::string_view text, Style style) {
    Rect r = clip_to_canvas(canvas, clip);
    if (y < r.y || y >= r.y + r.h) return 0;
    int used = 0;
    for (char32_t ch : decode_utf8(text)) {
        int w = canvas.char_width(ch);
        if (w == 0) continue;
        if (x + used + w > r.x + r.w) break;
        if (x + used >= r.x) canvas.put(x + used, y, ch, style);
        used += w;
    }
    return used;
}

int paragraph(Canvas& canvas, Rect area, std::string_view text, Style style, bool wrap) {
    int row = 0;
    std::size_t start = 0;
    while (start <= text.size()) {
        std::size_t end = text.find('\n', start);
        std::string_view logical = text.substr(start, end == std::string_view::npos ? std::string_view::npos : end - start);
        std::u32string decoded = decode_utf8(logical);
        std::vector<std::u32string> lines = wrap ? wrap_line(canvas, decoded, area.w) : std::vector<std::u32string>{decoded};
        if (decoded.empty()) lines = {U""};
        for (const auto& line : lines) {
            if (row >= area.h) return row;
            print(canvas, area, area.x, area.y + row, encode_utf8(line), style);
            ++row;
        }
        if (end == std::string_view::npos) break;
        start = end + 1;
    }
    return row;
}

Rect box(Canvas& canvas, Rect area, std::string_view title, Style border, Style title_style, int padding) {
    if (area.w < 2 || area.h < 2) return {area.x, area.y, 0, 0};
    int right = area.x + area.w - 1, bottom = area.y + area.h - 1;
    Rect clip = area;
    for (int x = area.x + 1; x < right; ++x) {
        canvas.put(x, area.y, U'─', border);
        canvas.put(x, bottom, U'─', border);
    }
    for (int y = area.y + 1; y < bottom; ++y) {
        canvas.put(area.x, y, U'│', border);
        canvas.put(right, y, U'│', border);
        for (int x = area.x + 1; x < right; ++x) canvas.put(x, y, U' ', Style{});
    }
    canvas.put(area.x, area.y, U'╭', border);
    canvas.put(right, area.y, U'╮', border);
    canvas.put(area.x, bottom, U'╰', border);
    canvas.put(right, bottom, U'╯', border);

    if (!title.empty()) {
        Rect title_clip{area.x + 1, area.y, area.w - 2, 1};
        int used = print(canvas, title_clip, area.x + 2, area.y, " ", border);
        used += print(canvas, title_clip, area.x + 2 + used, area.y, title, title_style);
        print(canvas, title_clip, area.x + 2 + used, area.y, " ", border);
    }
    (void)clip;
    return area.inner(1 + padding, 1 + padding);
}

void gauge(Canvas& canvas, Rect area, double ratio, std::string_view label, Color filled, Color empty) {
    if (area.empty()) return;
    ratio = std::clamp(ratio, 0.0, 1.0);
    int filled_cells = static_cast<int>(std::lround(ratio * area.w));
    int label_width = text_width(canvas, label);
    int label_start = area.x + std::max(0, (area.w - label_width) / 2);

    std::u32string chars = decode_utf8(label);
    std::vector<std::pair<int, char32_t>> label_cells;
    int pos = label_start;
    for (char32_t ch : chars) {
        label_cells.push_back({pos, ch});
        pos += std::max(1, canvas.char_width(ch));
    }
    for (int x = 0; x < area.w; ++x) {
        bool is_filled = x < filled_cells;
        Style style{is_filled ? Color::Black : Color::White, is_filled ? filled : empty, false};
        canvas.put(area.x + x, area.y, U' ', style);
    }
    for (auto [px, ch] : label_cells) {
        int x = px - area.x;
        if (x < 0 || x >= area.w) continue;
        bool is_filled = x < filled_cells;
        canvas.put(px, area.y, ch, Style{is_filled ? Color::Black : Color::White, is_filled ? filled : empty, true});
    }
}

// --- TextCanvas ----------------------------------------------------------------------------------

TextCanvas::TextCanvas(int width, int height)
    : width_(std::max(0, width)), height_(std::max(0, height)), cells_(static_cast<std::size_t>(width_) * height_) {}

void TextCanvas::put(int x, int y, char32_t ch, Style style) {
    if (x < 0 || y < 0 || x >= width_ || y >= height_) return;
    auto at = [&](int cx) -> Cell& { return cells_[static_cast<std::size_t>(y) * width_ + cx]; };

    // Overwriting half of a wide character blanks the other half.
    if (at(x).ch == kContinuation && x > 0) at(x - 1) = Cell{};
    if (x + 1 < width_ && at(x + 1).ch == kContinuation && char_width(at(x).ch) != 1) at(x + 1) = Cell{};

    at(x) = Cell{ch, style};
    if (char_width(ch) == 2 && x + 1 < width_) at(x + 1) = Cell{kContinuation, style};
}

std::string TextCanvas::line(int y) const {
    std::u32string row;
    for (int x = 0; x < width_; ++x) {
        char32_t ch = cells_[static_cast<std::size_t>(y) * width_ + x].ch;
        if (ch != kContinuation) row.push_back(ch);
    }
    while (!row.empty() && row.back() == U' ') row.pop_back();
    return encode_utf8(row);
}

std::string TextCanvas::to_string() const {
    std::string out;
    for (int y = 0; y < height_; ++y) {
        out += line(y);
        out.push_back('\n');
    }
    return out;
}

Style TextCanvas::style_at(int x, int y) const {
    if (x < 0 || y < 0 || x >= width_ || y >= height_) return {};
    return cells_[static_cast<std::size_t>(y) * width_ + x].style;
}

} // namespace termfarm
