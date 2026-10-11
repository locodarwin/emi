PREFIX  ?= /usr/local
BINDIR   = $(PREFIX)/bin
BIN      = target/release/emi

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

# `install` deliberately does not depend on `build`. It used to, which meant
# `sudo make install` compiled as root and left a `target/` the user could no
# longer write to - which is how this repository's own `target/` came to be
# owned by root for two milestones. Build as yourself, then install; the
# second step is the only one that may need to be root, and all it does is
# copy one file.
install:
	@test -x $(BIN) || { \
		echo "emi: $(BIN) is not built. Run 'make build' first, as yourself rather than root." >&2; \
		exit 1; }
	install -Dm755 $(BIN) $(DESTDIR)$(BINDIR)/emi

uninstall:
	rm -f $(DESTDIR)$(BINDIR)/emi
