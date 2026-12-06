#pragma once

#include <stdexcept>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace wgq {

class JsonError : public std::runtime_error {
public:
    using std::runtime_error::runtime_error;
};

// A minimal JSON document model, enough to read artifact catalogs.
class JsonValue {
public:
    enum class Type { Null, Bool, Number, String, Array, Object };

    Type type = Type::Null;
    bool boolean = false;
    double number = 0;
    std::string string;
    std::vector<JsonValue> items;
    std::vector<std::pair<std::string, JsonValue>> members;

    bool is_object() const { return type == Type::Object; }
    bool is_array() const { return type == Type::Array; }
    bool is_string() const { return type == Type::String; }

    // Returns the member named `key` of an object, or nullptr.
    const JsonValue* find(std::string_view key) const;
};

// Parses a complete JSON text (UTF-8, optional BOM). Throws JsonError.
JsonValue parse_json(std::string_view text);

} // namespace wgq
