# ─────────────────────────────────────────────────────────────────────────────
# Snappy Dock Makefile (pure-Rust single binary)
# ─────────────────────────────────────────────────────────────────────────────

CARGO ?= cargo
CARGO_FLAGS ?=

PACKAGE := snappy-dock
SETTINGS_PACKAGE := snappy-settings
BIN_NAME := snappy-dock
SETTINGS_BIN_NAME := snappy-settings

PREFIX ?= /usr/local
BINDIR ?= $(PREFIX)/bin
DATADIR ?= $(PREFIX)/share
APP_DATADIR ?= $(DATADIR)/snappy-dock
APPSDIR ?= $(DATADIR)/applications
ICONDIR ?= $(DATADIR)/icons/hicolor/scalable/apps

TARGET_DIR ?= target
RELEASE_BIN := $(TARGET_DIR)/release/$(BIN_NAME)
RELEASE_SETTINGS_BIN := $(TARGET_DIR)/release/$(SETTINGS_BIN_NAME)
CONFIG_EXAMPLE := config/config.ini.example
DESKTOP_FILE := config/dev.snappydock.settings.desktop
APP_ICON := assets/logo.svg

# Run a Cargo subcommand safely even when invoked under sudo/doas/su.
# - Under sudo/doas/su: drops privileges to the invoking user (or Cargo.toml owner),
#   restores their HOME/CARGO_HOME/RUSTUP_HOME/PATH (shell-agnostic, works with fish),
#   and fixes root-owned target/ artifacts if present.
# - Under real root without SUDO_USER/DOAS_USER where cargo already works (CI/containers):
#   runs cargo directly as root.
define run_cargo
	@if [ "$$(id -u)" -eq 0 ]; then \
		build_user=""; \
		if [ -n "$${SUDO_USER:-}" ] && [ "$$SUDO_USER" != "root" ]; then \
			build_user="$$SUDO_USER"; \
		elif [ -n "$${DOAS_USER:-}" ] && [ "$$DOAS_USER" != "root" ]; then \
			build_user="$$DOAS_USER"; \
		elif ! $(CARGO) --version >/dev/null 2>&1; then \
			toml_owner="$$(stat -c '%U' Cargo.toml 2>/dev/null || true)"; \
			if [ -n "$$toml_owner" ] && [ "$$toml_owner" != "root" ] && [ "$$toml_owner" != "UNKNOWN" ]; then \
				build_user="$$toml_owner"; \
			fi; \
		fi; \
		if [ -n "$$build_user" ]; then \
			build_home="$$(getent passwd "$$build_user" | cut -d: -f6)"; \
			if [ -z "$$build_home" ]; then \
				build_home="/home/$$build_user"; \
			fi; \
			cargo_home="$${CARGO_HOME:-$$build_home/.cargo}"; \
			rustup_home="$${RUSTUP_HOME:-$$build_home/.rustup}"; \
			case "$$cargo_home" in /root|/root/*) cargo_home="$$build_home/.cargo" ;; esac; \
			case "$$rustup_home" in /root|/root/*) rustup_home="$$build_home/.rustup" ;; esac; \
			build_path="$$cargo_home/bin:$$build_home/.local/bin:/usr/lib/rustup/bin:$$PATH"; \
			if [ -d "$(TARGET_DIR)" ] && [ "$$(stat -c '%u' "$(TARGET_DIR)" 2>/dev/null || echo 1)" -eq 0 ]; then \
				build_group="$$(id -gn "$$build_user" 2>/dev/null || echo "$$build_user")"; \
				echo "Fixing ownership of root-owned $(TARGET_DIR)/ for $$build_user..."; \
				chown -R "$$build_user:$$build_group" "$(TARGET_DIR)"; \
			fi; \
			if command -v runuser >/dev/null 2>&1; then \
				runuser -u "$$build_user" -- env \
					HOME="$$build_home" \
					CARGO_HOME="$$cargo_home" \
					RUSTUP_HOME="$$rustup_home" \
					PATH="$$build_path" \
					$(CARGO) $(1); \
			elif command -v sudo >/dev/null 2>&1; then \
				sudo -u "$$build_user" env \
					HOME="$$build_home" \
					CARGO_HOME="$$cargo_home" \
					RUSTUP_HOME="$$rustup_home" \
					PATH="$$build_path" \
					$(CARGO) $(1); \
			else \
				su -s /bin/sh "$$build_user" -c \
					"HOME='$$build_home' CARGO_HOME='$$cargo_home' RUSTUP_HOME='$$rustup_home' PATH='$$build_path' exec $(CARGO) $(1)"; \
			fi; \
		else \
			if ! $(CARGO) --version >/dev/null 2>&1; then \
				echo "Error: '$(CARGO)' is not available for root." >&2; \
				echo "Install a toolchain for root or invoke via sudo from your user account." >&2; \
				exit 1; \
			fi; \
			$(CARGO) $(1); \
		fi; \
	else \
		if $(CARGO) --version >/dev/null 2>&1; then \
			$(CARGO) $(1); \
		elif [ -x "$$HOME/.cargo/bin/$(CARGO)" ] || PATH="$$HOME/.cargo/bin:/usr/lib/rustup/bin:$$PATH" $(CARGO) --version >/dev/null 2>&1; then \
			PATH="$$HOME/.cargo/bin:/usr/lib/rustup/bin:$$PATH" $(CARGO) $(1); \
		else \
			echo "Error: '$(CARGO)' toolchain not found." >&2; \
			echo "Ensure Rust/rustup is installed and configured (e.g. 'rustup default stable')." >&2; \
			exit 1; \
		fi; \
	fi
endef

# Verify target directory (or its closest existing ancestor) is writable before building.
define check_writable
	@probe="$(1)"; \
	while [ ! -e "$$probe" ]; do \
		parent="$$(dirname "$$probe")"; \
		if [ "$$parent" = "$$probe" ]; then \
			break; \
		fi; \
		probe="$$parent"; \
	done; \
	if [ ! -w "$$probe" ]; then \
		echo "Error: cannot write to '$(1)' (permission denied on '$$probe')." >&2; \
		echo "Re-run with sudo:        sudo make $(2)" >&2; \
		echo "Or use a user prefix:    make $(2) PREFIX=\"\$$HOME/.local\"" >&2; \
		exit 1; \
	fi
endef

.PHONY: all build debug test check clippy fmt verify install install-user uninstall uninstall-user reinstall clean help

all: build

build:
	$(call run_cargo,build --release -p $(PACKAGE) -p $(SETTINGS_PACKAGE) $(CARGO_FLAGS))

debug:
	$(call run_cargo,build -p $(PACKAGE) -p $(SETTINGS_PACKAGE) $(CARGO_FLAGS))

test:
	$(call run_cargo,test --workspace $(CARGO_FLAGS))

check:
	$(call run_cargo,check --workspace --all-targets $(CARGO_FLAGS))

clippy:
	$(call run_cargo,clippy --workspace --all-targets $(CARGO_FLAGS) -- -D warnings)

fmt:
	$(call run_cargo,fmt --all -- --check)

verify: test clippy

install:
	$(call check_writable,$(DESTDIR)$(BINDIR),install)
	$(call check_writable,$(DESTDIR)$(APP_DATADIR),install)
	$(call check_writable,$(DESTDIR)$(APPSDIR),install)
	$(call check_writable,$(DESTDIR)$(ICONDIR),install)
	@$(MAKE) --no-print-directory build
	@if [ ! -f "$(RELEASE_BIN)" ] || [ ! -f "$(RELEASE_SETTINGS_BIN)" ]; then \
		echo "Error: expected binaries ('$(RELEASE_BIN)' and '$(RELEASE_SETTINGS_BIN)') were not produced." >&2; \
		exit 1; \
	fi
	@echo "Installing $(BIN_NAME) and $(SETTINGS_BIN_NAME) to $(DESTDIR)$(BINDIR)..."
	install -d "$(DESTDIR)$(BINDIR)"
	rm -f "$(DESTDIR)$(BINDIR)/$(BIN_NAME)" "$(DESTDIR)$(BINDIR)/$(SETTINGS_BIN_NAME)"
	install -m 755 "$(RELEASE_BIN)" "$(DESTDIR)$(BINDIR)/$(BIN_NAME)"
	install -m 755 "$(RELEASE_SETTINGS_BIN)" "$(DESTDIR)$(BINDIR)/$(SETTINGS_BIN_NAME)"
	@echo "Installing example config to $(DESTDIR)$(APP_DATADIR)..."
	install -d "$(DESTDIR)$(APP_DATADIR)"
	install -m 644 "$(CONFIG_EXAMPLE)" "$(DESTDIR)$(APP_DATADIR)/config.ini.example"
	@echo "Installing desktop entry and icon to $(DESTDIR)$(APPSDIR) and $(DESTDIR)$(ICONDIR)..."
	install -d "$(DESTDIR)$(APPSDIR)" "$(DESTDIR)$(ICONDIR)"
	install -m 644 "$(DESKTOP_FILE)" "$(DESTDIR)$(APPSDIR)/dev.snappydock.settings.desktop"
	install -m 644 "$(APP_ICON)" "$(DESTDIR)$(ICONDIR)/dev.snappydock.settings.svg"
	@if [ -z "$(DESTDIR)" ]; then \
		command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -f -t "$(DATADIR)/icons/hicolor" 2>/dev/null || true; \
		command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$(APPSDIR)" 2>/dev/null || true; \
	fi
	@echo ""
	@echo "Installation complete!"
	@echo "  Binaries: $(DESTDIR)$(BINDIR)/$(BIN_NAME), $(DESTDIR)$(BINDIR)/$(SETTINGS_BIN_NAME)"
	@echo "  Config:   $(DESTDIR)$(APP_DATADIR)/config.ini.example"
	@echo "  Desktop:  $(DESTDIR)$(APPSDIR)/dev.snappydock.settings.desktop"
	@echo "  Icon:     $(DESTDIR)$(ICONDIR)/dev.snappydock.settings.svg"
	@echo "You can now run '$(BIN_NAME)' or '$(BIN_NAME) --config-gui' from your terminal."

install-user:
	@if [ "$$(id -u)" -eq 0 ] && [ -n "$${SUDO_USER:-}" ]; then \
		echo "Error: do not run 'install-user' with sudo; run 'make install-user' as your user." >&2; \
		exit 1; \
	fi
	@$(MAKE) --no-print-directory install PREFIX="$$HOME/.local"

uninstall:
	$(call check_writable,$(DESTDIR)$(BINDIR),uninstall)
	$(call check_writable,$(DESTDIR)$(APP_DATADIR),uninstall)
	$(call check_writable,$(DESTDIR)$(APPSDIR),uninstall)
	$(call check_writable,$(DESTDIR)$(ICONDIR),uninstall)
	@echo "Removing binaries from $(DESTDIR)$(BINDIR)..."
	rm -f "$(DESTDIR)$(BINDIR)/$(BIN_NAME)" "$(DESTDIR)$(BINDIR)/$(SETTINGS_BIN_NAME)"
	@echo "Removing shared data, desktop entry, and icon..."
	rm -rf "$(DESTDIR)$(APP_DATADIR)"
	rm -f "$(DESTDIR)$(APPSDIR)/dev.snappydock.settings.desktop"
	rm -f "$(DESTDIR)$(ICONDIR)/dev.snappydock.settings.svg"
	@if [ -z "$(DESTDIR)" ]; then \
		command -v gtk-update-icon-cache >/dev/null 2>&1 && gtk-update-icon-cache -q -f -t "$(DATADIR)/icons/hicolor" 2>/dev/null || true; \
		command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database -q "$(APPSDIR)" 2>/dev/null || true; \
	fi
	@echo ""
	@echo "User configuration in ~/.config/snappy-dock was preserved."
	@echo "Uninstall complete!"

uninstall-user:
	@if [ "$$(id -u)" -eq 0 ] && [ -n "$${SUDO_USER:-}" ]; then \
		echo "Error: do not run 'uninstall-user' with sudo; run 'make uninstall-user' as your user." >&2; \
		exit 1; \
	fi
	@$(MAKE) --no-print-directory uninstall PREFIX="$$HOME/.local"

reinstall:
	@$(MAKE) --no-print-directory uninstall
	@$(MAKE) --no-print-directory install

clean:
	@echo "Cleaning build files..."
	rm -rf "$(TARGET_DIR)"

help:
	@echo "Snappy Dock build targets:"
	@echo "  make                 Build release binary (default)"
	@echo "  make build           Build release binary ($(RELEASE_BIN))"
	@echo "  make debug           Build debug binary"
	@echo "  make test            Run all workspace unit tests"
	@echo "  make check           Run cargo check on all workspace targets"
	@echo "  make clippy          Run strict clippy lints (-D warnings)"
	@echo "  make fmt             Check Rust formatting"
	@echo "  make verify          Run test + clippy verification gate"
	@echo "  make install         Build and install to \$$PREFIX (supports sudo)"
	@echo "  make install-user    Build and install to ~/.local (no sudo)"
	@echo "  make uninstall       Remove installed files from \$$PREFIX"
	@echo "  make uninstall-user  Remove installed files from ~/.local"
	@echo "  make reinstall       Uninstall and cleanly reinstall"
	@echo "  make clean           Remove $(TARGET_DIR)/ build artifacts"
	@echo "  make help            Show this help message"
	@echo ""
	@echo "Common variables:"
	@echo "  PREFIX=$(PREFIX)     DESTDIR=$(DESTDIR)"
	@echo "  CARGO=$(CARGO)           CARGO_FLAGS=$(CARGO_FLAGS)"
