PREFIX ?= $(HOME)/.local
BIN     = saturn-art
CARGO  ?= cargo

.PHONY: all build run install uninstall test snapshot clean demo

all: build

build:
	$(CARGO) build --release

run: build
	./target/release/$(BIN)

install: build
	install -Dm755 target/release/$(BIN) $(PREFIX)/bin/$(BIN)

uninstall:
	rm -f $(PREFIX)/bin/$(BIN)

test:
	$(CARGO) test --release

snapshot: build
	./target/release/$(BIN) --snapshot preview.ppm --cols 240 --rows 70 --time 6

demo: build
	sh scripts/demo.sh demo.gif

clean:
	$(CARGO) clean
