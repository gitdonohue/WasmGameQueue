#pragma once

#include "app.hpp"
#include "canvas.hpp"

namespace termfarm {

// Draws the whole screen for the current app state.
void draw(Canvas& canvas, const App& app);

} // namespace termfarm
