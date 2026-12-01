// Declaration constructs a go.mod can carry.
module example.com/hylla/unitkinds

go 1.22

toolchain go1.22.0

require example.com/hylla/unitkinds/dep v0.1.0

require (
	example.com/hylla/unitkinds/other v0.2.0
	example.com/hylla/unitkinds/third v0.3.0 // indirect
)

replace example.com/hylla/unitkinds/dep => ./dep

replace (
	example.com/hylla/unitkinds/other => ./other
)

exclude example.com/hylla/unitkinds/third v0.2.0

retract v0.0.1
