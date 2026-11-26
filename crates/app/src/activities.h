// Plasma's activities, through its activity manager on D-Bus: see activities.rs.
#pragma once

#include "rust/cxx.h"

namespace kapelle {

void watch_activities();
rust::String current_activity();
rust::Vec<rust::String> list_activities();

} // namespace kapelle
