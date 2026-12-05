# All build output goes to $(BUILDS). The maintainer's Mac runs every tool through a wrapper
# (dev-external) that keeps it on an external disk; anywhere else the tools run directly and
# the output lands in build/ inside the repository. Override either: make BUILDS=/some/dir
DEV ?= $(wildcard $(HOME)/.local/bin/dev-external)
ifeq ($(DEV),)
BUILDS ?= $(CURDIR)/build
else
BUILDS ?= /Volumes/1TB_NVMe_SN850X/Dev/Symaira_Dev/builds/symaira-soundworks
endif
export CARGO_TARGET_DIR := $(BUILDS)/target
ENGINE_BUILD := $(BUILDS)/engine/.build
ENGINE_OUT := $(ENGINE_BUILD)/out/Products/Release
PREFIX ?= $(HOME)/.local

.PHONY: build test lint fmt check engine install apple-test apple-build apple-check apple-release apple-install dmg

build:
	$(DEV) cargo build --workspace

test:
	$(DEV) cargo test --workspace

lint:
	$(DEV) cargo fmt --all --check
	$(DEV) cargo clippy --workspace --all-targets -- -D warnings

fmt:
	$(DEV) cargo fmt --all

check: lint test

# The model worker (Swift, MLX).
engine:
	$(DEV) swift build -c release --package-path engine --scratch-path $(ENGINE_BUILD)

# CLI and worker under $(PREFIX): bin/symsound and libexec/symsound/.
install: engine
	$(DEV) cargo build --release -p symsound
	scripts/install.sh "$(PREFIX)" "$(CARGO_TARGET_DIR)/release/symsound" "$(ENGINE_OUT)"

# The app: package tests, generated Xcode project, build, interface review.
APPLE_BUILDS := $(BUILDS)/apple
# The interface review of the pinned CoreKit, from the checkout that apple-build resolves.
GUI_REVIEW := $(APPLE_BUILDS)/SourcePackages/checkouts/symaira-corekit/swift/scripts/gui-review.py

apple-test:
	$(DEV) swift test --package-path apple --scratch-path $(APPLE_BUILDS)/.build

XCODEBUILD_FLAGS ?=

apple-build:
	cd apple && xcodegen generate --quiet
	$(DEV) xcodebuild -project apple/SymairaSoundworks.xcodeproj -scheme SymairaSoundworks -configuration Debug \
		-derivedDataPath $(APPLE_BUILDS)/DerivedData -clonedSourcePackagesDirPath $(APPLE_BUILDS)/SourcePackages \
		$(XCODEBUILD_FLAGS) -quiet build

apple-check: apple-test apple-build
	python3 -I scripts/check-strings.py
	python3 -I $(GUI_REVIEW) --fail-on error apple/Sources apple/App

# The app in release configuration. `apple-install` copies it to $(APP_DIR); it finds symsound in
# ~/.local/bin, so run `make install` as well. `dmg` puts symsound and the worker into the app and
# makes a signed, notarized disk image (scripts/package-dmg.sh names what it needs).
APP_DIR ?= /Applications
APP_NAME := Symaira Soundworks.app
APP_RELEASE := $(APPLE_BUILDS)/DerivedData/Build/Products/Release/$(APP_NAME)

apple-release:
	cd apple && xcodegen generate --quiet
	$(DEV) xcodebuild -project apple/SymairaSoundworks.xcodeproj -scheme SymairaSoundworks -configuration Release \
		-derivedDataPath $(APPLE_BUILDS)/DerivedData -clonedSourcePackagesDirPath $(APPLE_BUILDS)/SourcePackages \
		-quiet build

apple-install: apple-release
	mkdir -p "$(APP_DIR)"
	rm -rf "$(APP_DIR)/$(APP_NAME).new"
	ditto "$(APP_RELEASE)" "$(APP_DIR)/$(APP_NAME).new"
	rm -rf "$(APP_DIR)/$(APP_NAME)"
	mv "$(APP_DIR)/$(APP_NAME).new" "$(APP_DIR)/$(APP_NAME)"
	@echo "installed $(APP_DIR)/$(APP_NAME)"

dmg: engine apple-release
	$(DEV) cargo build --release -p symsound
	scripts/package-dmg.sh "$(APP_RELEASE)" "$(CARGO_TARGET_DIR)/release/symsound" "$(ENGINE_OUT)" "$(BUILDS)/dmg"
