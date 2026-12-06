#include "wgq/json.hpp"

#include <charconv>
#include <format>

namespace wgq {

const JsonValue* JsonValue::find(std::string_view key) const {
    if (type != Type::Object) return nullptr;
    for (const auto& [name, value] : members) {
        if (name == key) return &value;
    }
    return nullptr;
}

namespace {

class Parser {
public:
    explicit Parser(std::string_view text) : text_(text) {}

    JsonValue parse_document() {
        if (text_.starts_with("\xEF\xBB\xBF")) pos_ = 3;
        JsonValue value = parse_value(0);
        skip_whitespace();
        if (pos_ != text_.size()) fail("Unexpected trailing characters");
        return value;
    }

private:
    [[noreturn]] void fail(const std::string& what) const {
        throw JsonError(std::format("{} at offset {}.", what, pos_));
    }

    void skip_whitespace() {
        while (pos_ < text_.size() && (text_[pos_] == ' ' || text_[pos_] == '\t' || text_[pos_] == '\n' || text_[pos_] == '\r')) {
            ++pos_;
        }
    }

    char peek() {
        if (pos_ >= text_.size()) fail("Unexpected end of JSON");
        return text_[pos_];
    }

    void expect_literal(std::string_view literal) {
        if (text_.substr(pos_, literal.size()) != literal) fail("Invalid JSON literal");
        pos_ += literal.size();
    }

    JsonValue parse_value(int depth) {
        if (depth > 64) fail("JSON nesting is too deep");
        skip_whitespace();
        JsonValue v;
        switch (peek()) {
        case '{': return parse_object(depth);
        case '[': return parse_array(depth);
        case '"':
            v.type = JsonValue::Type::String;
            v.string = parse_string();
            return v;
        case 't':
            expect_literal("true");
            v.type = JsonValue::Type::Bool;
            v.boolean = true;
            return v;
        case 'f':
            expect_literal("false");
            v.type = JsonValue::Type::Bool;
            return v;
        case 'n': expect_literal("null"); return v;
        default: return parse_number();
        }
    }

    JsonValue parse_number() {
        std::size_t start = pos_;
        while (pos_ < text_.size() && (std::string_view("+-0123456789.eE").find(text_[pos_]) != std::string_view::npos)) ++pos_;
        JsonValue v;
        v.type = JsonValue::Type::Number;
        auto [ptr, ec] = std::from_chars(text_.data() + start, text_.data() + pos_, v.number);
        if (start == pos_ || ec != std::errc() || ptr != text_.data() + pos_) fail("Invalid JSON number");
        return v;
    }

    static void append_utf8(std::string& out, std::uint32_t cp) {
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

    std::uint32_t parse_hex4() {
        if (pos_ + 4 > text_.size()) fail("Truncated \\u escape");
        std::uint32_t value = 0;
        auto [ptr, ec] = std::from_chars(text_.data() + pos_, text_.data() + pos_ + 4, value, 16);
        if (ec != std::errc() || ptr != text_.data() + pos_ + 4) fail("Invalid \\u escape");
        pos_ += 4;
        return value;
    }

    std::string parse_string() {
        ++pos_; // opening quote
        std::string out;
        while (true) {
            char c = peek();
            ++pos_;
            if (c == '"') return out;
            if (static_cast<unsigned char>(c) < 0x20) fail("Control character in JSON string");
            if (c != '\\') {
                out.push_back(c);
                continue;
            }
            char esc = peek();
            ++pos_;
            switch (esc) {
            case '"': out.push_back('"'); break;
            case '\\': out.push_back('\\'); break;
            case '/': out.push_back('/'); break;
            case 'b': out.push_back('\b'); break;
            case 'f': out.push_back('\f'); break;
            case 'n': out.push_back('\n'); break;
            case 'r': out.push_back('\r'); break;
            case 't': out.push_back('\t'); break;
            case 'u': {
                std::uint32_t cp = parse_hex4();
                if (cp >= 0xD800 && cp <= 0xDBFF) {
                    if (text_.substr(pos_, 2) != "\\u") fail("Unpaired surrogate in JSON string");
                    pos_ += 2;
                    std::uint32_t low = parse_hex4();
                    if (low < 0xDC00 || low > 0xDFFF) fail("Invalid surrogate pair in JSON string");
                    cp = 0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00);
                } else if (cp >= 0xDC00 && cp <= 0xDFFF) {
                    fail("Unpaired surrogate in JSON string");
                }
                append_utf8(out, cp);
                break;
            }
            default: fail("Invalid escape in JSON string");
            }
        }
    }

    JsonValue parse_array(int depth) {
        ++pos_;
        JsonValue v;
        v.type = JsonValue::Type::Array;
        skip_whitespace();
        if (peek() == ']') {
            ++pos_;
            return v;
        }
        while (true) {
            v.items.push_back(parse_value(depth + 1));
            skip_whitespace();
            char c = peek();
            ++pos_;
            if (c == ']') return v;
            if (c != ',') fail("Expected ',' or ']' in JSON array");
        }
    }

    JsonValue parse_object(int depth) {
        ++pos_;
        JsonValue v;
        v.type = JsonValue::Type::Object;
        skip_whitespace();
        if (peek() == '}') {
            ++pos_;
            return v;
        }
        while (true) {
            skip_whitespace();
            if (peek() != '"') fail("Expected a string key in JSON object");
            std::string key = parse_string();
            skip_whitespace();
            if (peek() != ':') fail("Expected ':' in JSON object");
            ++pos_;
            v.members.emplace_back(std::move(key), parse_value(depth + 1));
            skip_whitespace();
            char c = peek();
            ++pos_;
            if (c == '}') return v;
            if (c != ',') fail("Expected ',' or '}' in JSON object");
        }
    }

    std::string_view text_;
    std::size_t pos_ = 0;
};

} // namespace

JsonValue parse_json(std::string_view text) { return Parser(text).parse_document(); }

} // namespace wgq
