---
title: Install
summary: Install the app on Linux or Windows, and know which program opens the window and which runs the commands.
order: 2
---

Here you install the app and check the download. Download the file for your system from the Releases page of the project on GitHub. Each file has a `.sha256` file next to it.

## Linux

You need a 64-bit Linux with X11 or Wayland and a Vulkan driver, such as Ubuntu 22.04 or newer. Most desktops have both.

On Debian or Ubuntu, install the `.deb` file:

```sh
sudo apt install ./oxabl-schema_VERSION_amd64.deb
```

On another Linux, use the `.tar.gz` file:

1. Unpack it: `tar -xzf oxabl-schema-VERSION-x86_64-linux.tar.gz`.
2. Copy `oxabl-schema` to a folder on your `PATH`, such as `~/.local/bin`.
3. To find the app in your menu, copy `oxabl-schema.desktop` to `~/.local/share/applications` and `oxabl-schema.svg` to `~/.local/share/icons/hicolor/scalable/apps`.

On Linux one program does both: `oxabl-schema` opens the window, and `oxabl-schema summary schema.df` runs a command. See [Command line](command-line.md).

## Windows

You need 64-bit Windows 10 or newer. The `.zip` file holds two programs:

- `oxabl-schema.exe` opens the window. Start it from Explorer or a shortcut.
- `oxabl-schema-cli.exe` runs the commands in a terminal, such as `oxabl-schema-cli summary schema.df` or `oxabl-schema-cli mcp-stdio`.

1. Unpack the zip into a folder of your own, such as `%LOCALAPPDATA%\Programs\oxabl-schema`.
2. To start the window from the Start menu, right-click `oxabl-schema.exe` and choose **Pin to Start**.
3. To run the commands from any terminal, add the folder to your `PATH`.

Where the guide writes `oxabl-schema` for a command, type `oxabl-schema-cli` on Windows.

## Check a download

Compare the file with its `.sha256` file.

On Linux:

```sh
sha256sum -c oxabl-schema-VERSION-x86_64-linux.tar.gz.sha256
```

On Windows, in PowerShell, the hash that this prints must match the first word of the `.sha256` file:

```powershell
(Get-FileHash oxabl-schema-VERSION-x86_64-windows.zip -Algorithm SHA256).Hash.ToLower()
```
