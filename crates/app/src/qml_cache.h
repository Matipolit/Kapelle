// QML compiled ahead of time: see qml_cache.rs.
#pragma once

#include <cstdint>

#include "rust/cxx.h"

namespace kapelle {

void add_qml_unit(rust::Str path, rust::Slice<const std::uint8_t> data);
void register_qml_cache();

} // namespace kapelle
