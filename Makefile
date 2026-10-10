PREFIX  ?= /usr/local
BINDIR   = $(PREFIX)/bin

.PHONY: all build test fmt lint unit clean install uninstall

all: build

build:
	cargo build --release

test: fmt lint unit

fmt:
	cargo fmt --check

lint:
	cargo clippy --all-targets -- -D warnings

unit:
	cargo test

clean:
	cargo clean

install: build
	install -Dm755 target/release/emi $(DESTDIR)$(BINDIR)/emi

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/emi