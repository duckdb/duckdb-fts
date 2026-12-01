#pragma once

#include "fts_common.hpp"

namespace duckdb_fts {

void RegisterFTSRenderHighlight(cxx::Extension &extension,
                                cxx::Factory &factory);

} // namespace duckdb_fts
