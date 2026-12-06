module silt.local/prototype/scp-slots

go 1.27

require (
	github.com/bobg/scp v0.0.0-20200806181904-bd9cd44cb8d3
	golang.org/x/crypto v0.45.0
)

require (
	github.com/davecgh/go-xdr v0.0.0-20161123171359-e6a2ba005892 // indirect
	golang.org/x/sys v0.38.0 // indirect
)

// Local copy of the pinned source with the documented singleton corrections.
replace github.com/bobg/scp => ./third_party/bobg-scp
