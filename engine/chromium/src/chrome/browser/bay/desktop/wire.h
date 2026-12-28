// Copyright 2026 Bay. Apache-2.0.
#ifndef CHROME_BROWSER_BAY_DESKTOP_WIRE_H_
#define CHROME_BROWSER_BAY_DESKTOP_WIRE_H_

#include <string>
#include <string_view>
#include <utility>

#include "base/json/json_writer.h"
#include "base/values.h"

// The JSON a native method answers the app with, and reading its arguments.
namespace bay::wire {

inline std::string Success(base::Value value = {}) {
  return base::WriteJson(base::DictValue().Set("value", std::move(value)))
      .value_or("{}");
}
inline std::string Failure(std::string_view code, std::string_view message) {
  return base::WriteJson(
             base::DictValue().Set(
                 "error",
                 base::DictValue().Set("code", code).Set("message", message)))
      .value_or("{}");
}
inline std::string InvalidArguments() {
  return Failure("invalid_args", "Invalid native method arguments");
}

inline const base::Value* At(const base::ListValue& args, size_t index) {
  return index < args.size() ? &args[index] : nullptr;
}
inline const std::string* Text(const base::ListValue& args, size_t index) {
  const auto* value = At(args, index);
  return value ? value->GetIfString() : nullptr;
}

}  // namespace bay::wire

#endif  // CHROME_BROWSER_BAY_DESKTOP_WIRE_H_
