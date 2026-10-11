# emi Configuration Examples

This document provides examples of emi's TOML configuration file showing various settings and their usage.

## Basic Configuration

```toml
# Basic configuration with default settings
keymap = "vim"
theme = "default"
wrap = true
tab_width = 4
```

## Complete Configuration Example

```toml
# Complete configuration with all settings
keymap = "modeless"
theme = "light"
wrap = false
tab_width = 8
root = "/home/user/documents"

[keys.normal]
# Normal mode keybindings
j = "down"
k = "up"
h = "left"
l = "right"
gg = "top"
G = "bottom"
# Add custom keybindings as needed
```

## Keymap Configuration

```toml
# Vim keymap (default)
keymap = "vim"

# Or modeless (CUA-style)
keymap = "modeless"

# Or with explicit CUA spelling
keymap = "cua"
```

## Theme Configuration

```toml
# Default theme (Catppuccin-style dark)
theme = "default"

# Light theme
theme = "light"

# Minimal theme
theme = "minimal"
```

## Session and Navigation Settings

```toml
# Set the root directory for file browser
root = "/home/user/projects"

# Wrap settings
wrap = true  # Enable soft wrap by default
tab_width = 4  # Tab character width in spaces
```

## Keybinding Overrides

```toml
# Override keybindings in normal mode
[keys.normal]
j = "down"
k = "up"
h = "left"
l = "right"
gg = "top"
G = "bottom"

# Override keybindings in insert mode  
[keys.insert]
# Insert mode bindings here
```

## Error Handling

Invalid configurations will produce clear error messages:

```toml
# This would produce an error:
invalid_setting = "value"  # Unknown key
```

Error message example: `/home/user/.config/emi/config.toml:1: invalid_setting is not a valid configuration key`

## Session File Structure

Session files are stored as `session.toml` beside the config and contain:

```toml
# Session file example
files = ["/home/user/doc1.md", "/home/user/doc2.md"]
active = 0

[[views]]
file = 0
line = 42
col = 10
scroll = 5
x_scroll = 0
wrap = true

[[windows]]
view = 0
x = 0.0
y = 0.0
width = 1.0
height = 1.0
```

## Default Configuration

If no config file exists, emi uses these defaults:
- keymap = "vim"
- theme = "default" 
- wrap = true
- tab_width = 4
- root = None