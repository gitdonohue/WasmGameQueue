#pragma once

#include <utility>
#include <variant>

namespace wgq {

// A small std::expected stand-in (C++20 has no std::expected). Use ok() / err() to build one.
template <class T, class E>
class Result {
public:
    static Result ok(T value) { return Result(std::in_place_index<0>, std::move(value)); }
    static Result err(E error) { return Result(std::in_place_index<1>, std::move(error)); }

    bool is_ok() const { return value_.index() == 0; }
    bool is_err() const { return value_.index() == 1; }
    explicit operator bool() const { return is_ok(); }

    T& value() & { return std::get<0>(value_); }
    const T& value() const& { return std::get<0>(value_); }
    T&& value() && { return std::get<0>(std::move(value_)); }
    E& error() & { return std::get<1>(value_); }
    const E& error() const& { return std::get<1>(value_); }
    E&& error() && { return std::get<1>(std::move(value_)); }

private:
    template <class... Args>
    explicit Result(Args&&... args) : value_(std::forward<Args>(args)...) {}

    std::variant<T, E> value_;
};

} // namespace wgq
