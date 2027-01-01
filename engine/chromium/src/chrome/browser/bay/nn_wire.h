// Copyright 2026 Bay. Apache-2.0.
//
// JSON in and out of the types in nn_calls.g.h: what its generated Read() and
// ToDict() are made of.

#ifndef CHROME_BROWSER_BAY_NN_WIRE_H_
#define CHROME_BROWSER_BAY_NN_WIRE_H_

#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <type_traits>
#include <utility>
#include <vector>

#include "base/memory/raw_ptr.h"
#include "base/values.h"

namespace bay::wire {

// How a T is read from a JSON value (From: false when it's of another kind,
// |wrong| the key a record misses) and written as one (To). This one is for
// the generated records, and for a text that's one of a few.
template <typename T>
struct Wire {
  static bool From(const base::Value& value, T& out, std::string_view& wrong) {
    if constexpr (std::is_enum_v<T>) {
      return value.is_string() && Named(value.GetString(), out);
    } else {
      return value.is_dict() && T::Read(value.GetDict(), out, wrong);
    }
  }
  static base::Value To(T value) {
    if constexpr (std::is_enum_v<T>) {
      return base::Value(Name(value));
    } else {
      return base::Value(std::move(value).ToDict());
    }
  }
};

template <>
struct Wire<bool> {
  static bool From(const base::Value& value, bool& out, std::string_view&) {
    out = value.GetIfBool().value_or(false);
    return value.is_bool();
  }
  static base::Value To(bool value) { return base::Value(value); }
};

template <>
struct Wire<int> {
  static bool From(const base::Value& value, int& out, std::string_view&) {
    out = value.GetIfInt().value_or(0);
    return value.is_int();
  }
  static base::Value To(int value) { return base::Value(value); }
};

template <>
struct Wire<double> {
  static bool From(const base::Value& value, double& out, std::string_view&) {
    out = value.GetIfDouble().value_or(0);
    return value.is_double() || value.is_int();
  }
  static base::Value To(double value) { return base::Value(value); }
};

template <>
struct Wire<std::string> {
  static bool From(const base::Value& value,
                   std::string& out,
                   std::string_view&) {
    if (!value.is_string()) {
      return false;
    }
    out = value.GetString();
    return true;
  }
  static base::Value To(std::string value) {
    return base::Value(std::move(value));
  }
};

// JSON a call passes on: where the arguments have it, and an answer's own.
template <>
struct Wire<raw_ptr<const base::Value>> {
  static bool From(const base::Value& value,
                   raw_ptr<const base::Value>& out,
                   std::string_view&) {
    out = &value;
    return true;
  }
};

template <>
struct Wire<raw_ptr<const base::ListValue>> {
  static bool From(const base::Value& value,
                   raw_ptr<const base::ListValue>& out,
                   std::string_view&) {
    out = value.GetIfList();
    return value.is_list();
  }
};

template <>
struct Wire<base::Value> {
  static base::Value To(base::Value value) { return value; }
};

template <>
struct Wire<base::ListValue> {
  static base::Value To(base::ListValue value) {
    return base::Value(std::move(value));
  }
};

template <typename T>
struct Wire<std::vector<T>> {
  static bool From(const base::Value& value,
                   std::vector<T>& out,
                   std::string_view& wrong) {
    if (!value.is_list()) {
      return false;
    }
    out.reserve(value.GetList().size());
    for (const base::Value& item : value.GetList()) {
      T read{};
      if (!Wire<T>::From(item, read, wrong)) {
        return false;
      }
      out.push_back(std::move(read));
    }
    return true;
  }
  static base::Value To(std::vector<T> value) {
    base::ListValue list;
    list.reserve(value.size());
    for (T& item : value) {
      list.Append(Wire<T>::To(std::move(item)));
    }
    return base::Value(std::move(list));
  }
};

template <typename T>
struct Wire<std::map<std::string, T>> {
  static bool From(const base::Value& value,
                   std::map<std::string, T>& out,
                   std::string_view& wrong) {
    if (!value.is_dict()) {
      return false;
    }
    for (const auto [key, item] : value.GetDict()) {
      if (!Wire<T>::From(item, out[key], wrong)) {
        return false;
      }
    }
    return true;
  }
  static base::Value To(std::map<std::string, T> value) {
    base::DictValue dict;
    for (auto& [key, item] : value) {
      dict.Set(key, Wire<T>::To(std::move(item)));
    }
    return base::Value(std::move(dict));
  }
};

// An optional one may be null, or its key missing.
template <typename T>
struct Wire<std::optional<T>> {
  static bool From(const base::Value& value,
                   std::optional<T>& out,
                   std::string_view& wrong) {
    return value.is_none() || Wire<T>::From(value, out.emplace(), wrong);
  }
  static base::Value To(std::optional<T> value) {
    return value ? Wire<T>::To(*std::move(value)) : base::Value();
  }
};

template <typename T>
constexpr bool kOptional = false;
template <typename T>
constexpr bool kOptional<std::optional<T>> = true;

// The value at |key|. False, with |wrong| the key, when it's missing or of
// another kind.
template <typename T>
bool Read(const base::DictValue& dict,
          std::string_view key,
          T& out,
          std::string_view& wrong) {
  const base::Value* value = dict.Find(key);
  if (value ? Wire<T>::From(*value, out, wrong) : kOptional<T>) {
    return true;
  }
  if (wrong.empty()) {
    wrong = key;
  }
  return false;
}

template <typename T>
base::Value Write(T value) {
  return Wire<T>::To(std::move(value));
}

}  // namespace bay::wire

#endif  // CHROME_BROWSER_BAY_NN_WIRE_H_
