# Changelog

<a name="0.2.1"></a>
## [0.2.1](https://github.com/maicol07/shellgate/compare/0.2.0...0.2.1)

> Released on January 01, 2027

### ♻️ Code Refactoring

- [`a01c134`](https://github.com/maicol07/shellgate/commit/a01c134100d8df576e83b00253417893841206bf) **app:** ♻️ move the shared drawing helpers out of the hub
- [`329148c`](https://github.com/maicol07/shellgate/commit/329148c1301b19cbd8c5737455de8ee25d139c55) **app:** 🚚 group the modules in pages and platform
- [`a7971d7`](https://github.com/maicol07/shellgate/commit/a7971d7c7da2e4717f72c8cf49045d9a629d7a4c) **app:** ♻️ split the files page in copies, edits and view

### ✅ Tests

- [`0ee7a01`](https://github.com/maicol07/shellgate/commit/0ee7a016156f378440c8a2632fa33d9a71d2b656) **core:** ✅ cover the changes of the vault, the edited files and the tree
- [`612b077`](https://github.com/maicol07/shellgate/commit/612b0771b4adfd1ef173c64026f63322003b0b0a) **cli:** ✅ run the executable with a home of its own
- [`87fcef3`](https://github.com/maicol07/shellgate/commit/87fcef3f5a098a055e6c44c35250d0017d46ca05) **app:** ✅ draw and use the whole window with a vault of its own

<a name="0.2.0"></a>
## [0.2.0](https://github.com/maicol07/shellgate/compare/0.1.0...0.2.0)

> Released on January 01, 2027

### ✨ Features

- <details><summary><a href="https://github.com/maicol07/shellgate/commit/3eb7b2188c5c16f5d96dc3c429ab2dcafa42ac71"><code>3eb7b21</code></a> ✨ use the system programs of macOS</summary>

  > The browser, the clipboard, `curl` and the console, and executables without `.exe`. The icon is compiled only for Windows.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/566643c2edb812e64981d96cf384fe8a9e5c30bc"><code>566643c</code></a> <b>core:</b> ✨ keep the data in the folders of macOS</summary>

  > Vault clones and files being edited are in Application Support, as the system may empty Caches. The file for `ssh -F` is in Caches: for a gateway `ssh` repeats its path without quotes.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/46a22b2e4457277dbe71ee6085071bffcb40a551"><code>46a22b2</code></a> <b>core:</b> ✨ open the terminals, IDEs and editors of macOS</summary>

  > Terminal, iTerm, Ghostty, WezTerm, Alacritty and Tabby. Warp has no documented way to run a command.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/f811c9801931ee08d25800329a9c070398d6995b"><code>f811c98</code></a> <b>core:</b> ✨ stop processes and tunnels on macOS</summary>

  > Each process has a group of its own. A tunnel ends even if Shellgate is killed: the kernel closes the pipe that its supervisor reads.

  </details>
- [`ea4ed8b`](https://github.com/maicol07/shellgate/commit/ea4ed8b9aa85297743210148ac6be8e6a74c1118) ✨ keep the passwords in the Keychain
- [`31dcadb`](https://github.com/maicol07/shellgate/commit/31dcadbb1241166ae41e301e15bd7be1360bd00d) **core:** ✨ use SSH agents and keys with the paths of macOS
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/221d29a51da66019ec3794686336b327c79c058b"><code>221d29a</code></a> ✨ work with the folders of macOS</summary>

  > For files, clones, Compose projects and MCP. WSL is not offered.

  </details>
- [`829d7ac`](https://github.com/maicol07/shellgate/commit/829d7ac52b24dd45f50ead0500d9160264d4f628) **core:** ✨ run the local shell and scripts of macOS
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/40d8a8f70378738994107c0f5967a6a964bc457f"><code>40d8a8f</code></a> <b>app:</b> ✨ draw the icons outside Windows</summary>

  > Only Windows has their font. This one has the drawings of Fluent UI System Icons (MIT) at the same codes, so the app and gpui-winui ask for them as before.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/daeffa210298ddc06a12fa41e6fe7d1438f16f82"><code>daeffa2</code></a> <b>app:</b> ✨ run the app on macOS</summary>

  > With its menu bar and the shortcuts with Cmd. Files go to Finder by copying and by dragging: those of other systems are promises when dragged, and are copied first for the clipboard. Terminals open in windows of their own.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/209bfcf0b316ed073208518b9ad4a5fdcca7d651"><code>209bfcf</code></a> <b>app:</b> ✨ use the system font and Cmd in the lists of macOS</summary>

  > From the branch `feat/macos-font-and-cmd` of the fork of gpui-winui.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/8a2909909b190871f8c7de52ab692e520951ee9c"><code>8a29099</code></a> ✨ find the programs of the user when Finder starts the app</summary>

  > Its PATH lacks Homebrew and the like, so it is read from a login shell.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/cabc9fc86dba221b50085a9b21ee9adeb8b58c7e"><code>cabc9fc</code></a> <b>app:</b> ✨ draw SF Symbols and follow the theme of macOS</summary>

  > With `gpui-component`, which has the components for macOS, and
  > `native-theme-gpui`, which gives it the colours and fonts of the system.

  </details>
- [`263f357`](https://github.com/maicol07/shellgate/commit/263f357f5c78eed58320bc6e4d234d6758b4401e) **app:** ✨ put the sidebar on the glass of macOS
- [`72f58bd`](https://github.com/maicol07/shellgate/commit/72f58bd29e17a8781949037d13b3f1acf70cf3b7) **app:** ✨ use buttons of macOS and menus of the system
- [`65a3563`](https://github.com/maicol07/shellgate/commit/65a356332d2eb3b4ba8eb9423a23fe8153f507f7) **app:** ✨ use dialogs of macOS
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/ff541137ed4850b59f8d74ed6ba039ee139ff73e"><code>ff54113</code></a> <b>app:</b> ✨ give each system its own window, from the same pages</summary>

  > The pages say what they show; `ui/windows` and `ui/macos` put it where the
  > programs of that system have it. On macOS the title and the buttons of the
  > page are in the bar, and the tabs are below it, only when there are some.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/63c9587146ab09a94c486dce59527a0cdc316daf"><code>63c9587</code></a> <b>app:</b> ✨ use the fields of macOS, and describe fields and buttons once</summary>

  > Fields, switches and lists are those of AppKit on macOS; buttons, marks and
  > choices are of `gpui-component`, because native ones would follow the scroll
  > of a list late. What is behind a native control is told with `surface`.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/e63cd3f38c3a6cbc912aeafe7c99a8be3d6dc766"><code>e63cd3f</code></a> <b>app:</b> ✨ describe messages, progress and scrolling once</summary>

  > On macOS the parts of a page are a segmented control of AppKit; messages,
  > progress and tips are of `gpui-component`.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/6021cb18b2bfef01c805f8a86667fc0a3442e3df"><code>6021cb1</code></a> <b>app:</b> ✨ lay out the pages as macOS does</summary>

  > The pages now say what they show by its meaning, and each system lays it
  > out in its own way: on macOS the search is in the bar, the titles are
  > outside the groups, labels and values share a line, and the actions of a
  > row appear under the mouse. Windows stays as it was.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/b3da37dbb101c322f93130f61bc62fbf79337f97"><code>b3da37d</code></a> <b>app:</b> ✨ open the settings in their own window on macOS</summary>

  > With Cmd+, and from the menu of the program, as the others do. They are no
  > longer in the sidebar there, and the tint of Mica, which only Windows has,
  > is not among them.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/e6901d6220c541d2048f08f5b20fb7e18c04b245"><code>e6901d6</code></a> <b>app:</b> ✨ make the window of the approvals one of macOS</summary>

  > It has the bar of the system, and the button that agrees is the last.
  > Commands and logs are in Menlo there: the font of Windows is missing, and
  > they were not in columns.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/c0461a19937b721e9ac55f6f5dd83479963ac3ba"><code>c0461a1</code></a> <b>app:</b> ✨ show the files in a table of AppKit on macOS</summary>

  > As in the list of Finder: columns that can be resized, the icons of the
  > system, the search by typing and its own way to select and drag. What a
  > list of files is, and what it tells the page, is described once for both
  > systems. On Windows it is the list of WinUI, as before.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/52abd21862b77041d7dee0559e063fb46fd0c20b"><code>52abd21</code></a> <b>app:</b> ✨ sort the files by clicking on the columns on macOS</summary>

  > The directories stay first, the selection follows its files, and the order
  > is kept in the other directories and systems of the pane.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/8eeaef3bbfa4165d1e1fa87b5caedd40b7cf96d4"><code>8eeaef3</code></a> <b>app:</b> ✨ sort the names of the files as Finder does</summary>

  > On macOS a number counts for its value, and accents and case follow the
  > language of the user. Foundation does the sort: its comparison contradicts
  > itself with some names, and the sort of Rust would end the program.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/44dcd5914a84cef06b7ed95bdb8edd0e2abe8378"><code>44dcd59</code></a> <b>app:</b> ✨ sort the names of the files as Explorer does on Windows</summary>

  > A number counts for its value there too, with the sort keys of the system.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/ff2d8e57e4c3368a178ddfe7ab182d43365155ee"><code>ff2d8e5</code></a> ✨ sort the names of the files as the system does in the TUI too</summary>

  > The order of Finder and Explorer goes from the app to core, which reads the
  > directories for all: app, TUI, CLI and MCP have the same one.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/a26caf1c11a10e5f1433b19f54ce7aa406730366"><code>a26caf1</code></a> <b>app:</b> ✨ show the settings of macOS in panes, in the bar of their window</summary>

  > The bar is the one of the system for the settings, with the title of the
  > pane that is shown. On Windows they are still one page.

  </details>
- [`4b1965d`](https://github.com/maicol07/shellgate/commit/4b1965d0d4ec5bb371beae1f9971e7cd12d78873) **app:** ✨ install the shellgate command from the menu on macOS
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/673c6300b3b26031591437d46316f7cd5c233928"><code>673c630</code></a> <b>core:</b> ✨ create a vault without git, and put it in a repository later</summary>

  > The repository is prepared aside and moved into the vault only once it is
  > sent, so a failure leaves the vault as it was.

  </details>
- [`4239dcc`](https://github.com/maicol07/shellgate/commit/4239dcc792472af6034158be9c789ea8e7e06917) **cli:** ✨ create and connect local vaults, and ask for one at the first start of the TUI
- [`2f5c15b`](https://github.com/maicol07/shellgate/commit/2f5c15b7fa51871854935331de66942aa8b8ddb5) **app:** ✨ ask which vault to use at the first start, and create local ones

### 🐛 Bug Fixes

- <details><summary><a href="https://github.com/maicol07/shellgate/commit/72f3398df0cc85b69c185c6a5df11b231fbe5fd1"><code>72f3398</code></a> <b>cli:</b> 🐛 find the approval window through a link</summary>

  > In the PATH of macOS `shellgate` is a link to the one of the bundle.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/f09d93b13e3cee9d9f1a482477f8221f49c170bf"><code>f09d93b</code></a> <b>core:</b> 🐛 copy folders from a Mac without its `._` files</summary>

  > Its `tar` adds one for each file with extended attributes.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/dc103aa8662785a8980fd90d93f1f98a5aec5bf2"><code>dc103aa</code></a> <b>app:</b> 🚨 remove what a system does not use</summary>

  > Each system leaves unused a part of what the pages say, and clippy stops
  > the build for it.

  </details>

### 💄 UI & Style

- <details><summary><a href="https://github.com/maicol07/shellgate/commit/0411ecd6d411bf54739ade8390d00c70e59a0f20"><code>0411ecd</code></a> <b>app:</b> 💄 make the sidebar of macOS as large as the others</summary>

  > Lines, text and icons have the medium size of the system.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/86506698f8e9e883bb0775ead6bacfc1980289dd"><code>8650669</code></a> <b>app:</b> 💄 close the tabs of macOS with a symbol of the system</summary>

  > It was the last glyph of Fluent there, and is smaller than the text now, as
  > in the programs of Apple.

  </details>

### ♻️ Code Refactoring

- <details><summary><a href="https://github.com/maicol07/shellgate/commit/d0fd6971ac134d6fb34a76c5c3db6accc50d6052"><code>d0fd697</code></a> <b>app:</b> ♻️ keep the folder of the copies apart from OLE</summary>

  > macOS needs it too.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/7ecea78e801d6c977f751ea2ba56ce7aeb7f5a82"><code>7ecea78</code></a> <b>app:</b> ♻️ import the components from one module</summary>

  > Each system can then have its own.

  </details>

### 📝 Docs changes

- [`55f08c5`](https://github.com/maicol07/shellgate/commit/55f08c58f26d718cb728dcf68733803a636c520a) 📝 show the app, the TUI and the CLI in the README
- [`426aacd`](https://github.com/maicol07/shellgate/commit/426aacd41f575b21e9d23f6e3fabf696477035cd) 📝 record the state of the macOS version
- [`d9d5853`](https://github.com/maicol07/shellgate/commit/d9d58531e12f52c32279e1f10cf08b84a0ad5708) 📝 describe the macOS version
- [`12f867c`](https://github.com/maicol07/shellgate/commit/12f867c5702611224736c84c2f5393f8ec57a07d) 📝 describe the components for macOS
- [`17c8945`](https://github.com/maicol07/shellgate/commit/17c894544faf2646cb751eb0e2d9d6708097ad02) 📝 record the first CI run on macOS

### ✅ Tests

- <details><summary><a href="https://github.com/maicol07/shellgate/commit/140d7f368d9e5e39d2e929894c1433c17992752f"><code>140d7f3</code></a> <b>core:</b> ✅ do not sign the commits of the tests</summary>

  > A signing key can ask for an approval.

  </details>

### 👷 Building scripts changes

- <details><summary><a href="https://github.com/maicol07/shellgate/commit/1ebcff920031c5b1d3bc477310f628759d1544da"><code>1ebcff9</code></a> 📦 make the disk image for macOS</summary>

  > Signed only ad hoc, as there is no Apple Developer account.

  </details>

### 👷 CI changes

- [`1017f51`](https://github.com/maicol07/shellgate/commit/1017f518771c12ae55bf0c7fabb9dd8ffb840292) 👷 check and release on macOS too

<a name="0.1.0"></a>
## 0.1.0

> Released on December 31, 2026

### ✨ Features

- [`62a98b0`](https://github.com/maicol07/shellgate/commit/62a98b090e522f476583c8707f84de5ed9d3d220) ✨ read XPipe vaults and resolve connection paths
- [`be85992`](https://github.com/maicol07/shellgate/commit/be85992b4cc643f94514057f3d9812a26d08b75d) ✨ add the shellgate command line
- [`3c10ffe`](https://github.com/maicol07/shellgate/commit/3c10ffe21d5bf8abdf3f1b2a439a037fb2bad554) ✨ add the desktop hub
- [`7484679`](https://github.com/maicol07/shellgate/commit/748467970b64e3a6c55a00e68e5a516722671367) ✨ merge vault changes field by field over git
- [`5d3fb39`](https://github.com/maicol07/shellgate/commit/5d3fb390fd99be57287463e738d237c8314a03f4) ✨ add workspaces, vault editing, identities and path checks
- [`52a60ea`](https://github.com/maicol07/shellgate/commit/52a60ea190f31ce358ec268d7cf38e2ffdb4e644) ✨ edit, synchronize and diagnose from the desktop app
- [`0e6b99f`](https://github.com/maicol07/shellgate/commit/0e6b99fb4a82a736e74eb137050c7565c0c70ac2) ✨ list and operate AWS, Kubernetes, Compose and Swarm
- [`50aa5a5`](https://github.com/maicol07/shellgate/commit/50aa5a5c3a3e082aff0e066aa5cd8b3ef4c6c400) ✨ add live state, logs, actions and cleanup to the command line
- [`2150167`](https://github.com/maicol07/shellgate/commit/2150167c5ccc89b769234b857a3e67213dd0b8f9) ✨ show live state, logs, actions and cleanup in the desktop app
- [`93d8ec6`](https://github.com/maicol07/shellgate/commit/93d8ec6ed51ece0d82ee0177c69d7ad045e0be26) ✨ show the app in English, with an Italian translation
- [`0c1754a`](https://github.com/maicol07/shellgate/commit/0c1754a84957de08434e0813a4a787ad461dfdd0) ✨ browse, copy and edit files of every system
- [`0a34f1d`](https://github.com/maicol07/shellgate/commit/0a34f1da6b63a66d8bbcba19c99c3fdace03f8fe) ✨ list and copy files from the command line
- [`d564f8b`](https://github.com/maicol07/shellgate/commit/d564f8b635164290316d7bfc0fb3342d9b5c1c28) ✨ browse files in the app and exchange them with Explorer
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/2e780f2dc54483c5262cccee335d755f83849662"><code>2e780f2</code></a> ✨ link connections to repositories, their clones and the IDEs</summary>

  > The link is in the vault. Existing clones are found or chosen, never cloned again. The minimum Rust version is now 1.101.

  </details>
- [`d17226d`](https://github.com/maicol07/shellgate/commit/d17226dd771db64135310b78b9f322331c1a448b) ✨ link, clone and open projects from the command line
- [`94e9db4`](https://github.com/maicol07/shellgate/commit/94e9db4463ca8556341c0314fb9a8e27e70f009e) ✨ link, clone and open projects in the app
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/982307042ef688cd34049c18bb40675d51e971a0"><code>9823070</code></a> ✨ add tunnels, scripts and the choice of the shell</summary>

  > Ports are kept in shellgate/ports.json, which XPipe leaves alone. A script runs only with the text that the user has approved.

  </details>
- [`44ae4ad`](https://github.com/maicol07/shellgate/commit/44ae4ad869c3b1cc5451bfd2839746a829b1dcfd) ✨ open ports, shells and scripts in the app
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/d31926f75d09298b766f9ca66a6c095d465547d1"><code>d31926f</code></a> ✨ add commands on several systems, environments and icons</summary>

  > Icons are kept as small images in shellgate/icons.json, so that other devices ask nobody.

  </details>
- [`f2da260`](https://github.com/maicol07/shellgate/commit/f2da26081d9479556302dd6346cd77d5d3173ed7) ✨ show several systems, environments and icons in the app
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/a6e5659b05fcc2f559634d1b1079fae9af5946d0"><code>a6e5659</code></a> ✨ use the SSH agent of Windows inside WSL</summary>

  > A systemd socket starts `shellgate agent-relay`, so that WSL needs no other program.

  </details>
- [`abbf604`](https://github.com/maicol07/shellgate/commit/abbf604e78dee376bb76cb9ec119942796347858) ✨ add an interface for the terminal
- [`88d1874`](https://github.com/maicol07/shellgate/commit/88d1874918def526ee742e468631b1c0098903c0) ✨ choose what AI agents may see and record what they do
- [`15c2bca`](https://github.com/maicol07/shellgate/commit/15c2bca81bbe8d561319290f25e8f1c021edbc52) ✨ serve the enabled connections to AI agents through MCP
- [`7c72607`](https://github.com/maicol07/shellgate/commit/7c7260789c47361c0edcfffbc7e95496735e83a7) **app:** 💫 smooth scrolling, page transitions and a side pane that closes
- [`33ed4e3`](https://github.com/maicol07/shellgate/commit/33ed4e3f9d2fb363698a392fd29fc689d50af646) **core:** ✨ arrange the connections by where they are
- [`fc73547`](https://github.com/maicol07/shellgate/commit/fc73547ca75c35ad32490c9e71a8fd8efc6a7cb3) **tui:** 🚸 show the connections as a tree
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/556bc1fc8bd8484dad95d3ea58057820916db4e5"><code>556bc1f</code></a> <b>app:</b> 🚸 reorganise the list, the details and the settings</summary>

  > The connections are a tree by place, with the kinds as filters above it. The details and the settings are split into sections.

  </details>
- [`0a89ee0`](https://github.com/maicol07/shellgate/commit/0a89ee071e8c99094f639e10843a6e3e37c8acc1) **core:** ✨ keep the nested categories of a vault
- [`050f059`](https://github.com/maicol07/shellgate/commit/050f0597aae6bd8bebbdbcdebb5582ca109cebf0) **cli:** ✨ open the interface without a command
- [`061b449`](https://github.com/maicol07/shellgate/commit/061b44902d3a6643532b9b72cf36eab45f334e49) **core:** ✨ tag several connections at once
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/c7527e6c5f2cc892a689674f7c8756571739d72d"><code>c7527e6</code></a> <b>app:</b> 🚸 add tabs, the menu of the categories and bulk actions</summary>

  > Each open system has its tab. The tree unfolds smoothly and draws only the lines near the window. Kinds, tags and states have a colour.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/8ca841aafb93de6f32054e82e707cd5e3ce059e8"><code>8ca841a</code></a> <b>core:</b> ✨ add the vault of a team</summary>

  > Connections are published one at a time from an allowed list of fields. They name an identity, which every member maps to their own on their PC. What looks like a secret or is personal is refused before the commit and before the push.

  </details>
- [`3b65bb2`](https://github.com/maicol07/shellgate/commit/3b65bb25df5f7445c9d5dab317c6dabd514a6dd2) **cli:** ✨ create a team, share connections and choose identities
- [`340cfc6`](https://github.com/maicol07/shellgate/commit/340cfc6925d51dffe76059f7fe5c59cf0bb53339) **app:** ✨ create a team, share connections and choose identities
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/d019e399e3e41624639bb6a06c56083ad20d100c"><code>d019e39</code></a> <b>app:</b> 🚸 explain the buttons with only an icon</summary>

  > Each has a tooltip, below it. The details close with the icon of a pane instead of a cross.

  </details>
- [`77407af`](https://github.com/maicol07/shellgate/commit/77407af679c63557812b59472eafda5ccc70b3fa) **app:** 🚸 join the ways to open a terminal in a split button
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/c197bd2ba2db1835579ccfcb68e3c97e8b14061b"><code>c197bd2</code></a> <b>app:</b> 💄 put the menu button and the real icon in the title bar</summary>

  > The line below the tabs reaches the edges of the window, and there is no empty space above them or below the menu.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/ea7e52dc348ead12f51e3ba0b5451b0f0dd8d401"><code>ea7e52d</code></a> <b>app:</b> 🚸 show the settings in a single page</summary>

  > Cards and expanders take the place of the separate pages.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/7a7fd88811e035f08f2c148e74b2f90634fc94db"><code>7a7fd88</code></a> <b>app:</b> 💫 animate the categories that open and close in the menu</summary>

  > The children unfold and fade with those below them. It turns back without a jump, and follows the reduced motion of Windows. The navigation view keeps to itself which items are expanded, so this comes from a fork of gpui-winui.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/009a2d43c4b63120ff4eb166c32c12c4476e4f93"><code>009a2d4</code></a> <b>app:</b> 💫 slide the bar of the selected connection between the lines</summary>

  > As in the menu, it stretches from a line to the next and is drawn only on the two.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/99ccac58d3a7eeb3800bf85e9f1757080b0284b5"><code>99ccac5</code></a> <b>app:</b> 💫 fade the background and the check box of the lines</summary>

  > Also the background of the headers of the groups. What is under the mouse is compared with what was painted, so that it is right after a scroll and when the mouse leaves the window.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/a78a5296f1730dface7b6682defb704e35b73f9e"><code>a78a529</code></a> <b>app:</b> 💄 show the categories of the list in an Expander</summary>

  > The header, the arrow and the slide are those of the library. What is
  > below a category follows its edge while it opens and closes.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/d1f8fc7e8e7e7bdb06f3eeed4afff28f5a3e241e"><code>d1f8fc7</code></a> <b>app:</b> 💫 slide the items of the menu to their new place</summary>

  > As in WinUI: categories show and hide at once, and the items below slide, also when the menu closes to icons.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/e1180645eaf3093c7c5886b77b91a484dea7243a"><code>e118064</code></a> <b>app:</b> 💫 fade the tooltips in and out</summary>

  > As in WinUI, through the fork of gpui-winui. With reduced motion they still show and hide at once.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/126725b925a0263279d175c4428f76a1ffbf29e5"><code>126725b</code></a> ✨ group the containers of Swarm and Compose</summary>

  > Stack, service and container, instead of a flat list. The names of Swarm
  > and the project in the vault are enough, before any question to Docker.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/62e24002c6e5d4900e3a22f27d0de62cc8e430f6"><code>62e2400</code></a> <b>app:</b> ✨ put the actions of a connection on its row</summary>

  > Icons with a tooltip for the terminal, the files, the log and a new tab,
  > more compact in the details too. The middle click opens a tab, and a copy
  > says that it was done.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/e7c884b561fb879f1a4080e4da653972418e3276"><code>e7c884b</code></a> <b>app:</b> 💄 say what a row holds under its name</summary>

  > The counts are plain text, next to the filters and the categories, and no
  > longer in the menu.

  </details>
- [`ee605c8`](https://github.com/maicol07/shellgate/commit/ee605c8691d73acce0d0d912cf54342cad485568) **app:** ✨ show the recent connections of each category and filter
- [`18764a9`](https://github.com/maicol07/shellgate/commit/18764a952f9aa373439692cfad2e31fa5e44d5cb) **app:** 💫 slide the rows to their new place when the filter changes
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/78334f3d67126d46cbe05ebc743ec5f8bb9c7516"><code>78334f3</code></a> ✨ add a default for the connections that agents see</summary>

  > It never counts for those of a team, which are enabled one by one.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/3844f11bae5e92096ef96644b8a435e37f2c2550"><code>3844f11</code></a> <b>app:</b> ✨ add a menu to the lines of the list</summary>

  > With the right button, the Menu key or Shift+F10, for the recent
  > connections and the categories too.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/2443242ca1b65413bda0ae1aed5c5d9d29733228"><code>2443242</code></a> ✨ show the logos of the sites that the systems serve</summary>

  > Off by default, from the site itself, Google or DuckDuckGo. The sites come
  > from the host, Route 53, or the Ingress and HTTPRoute of a pod. The images
  > stay on this PC.

  </details>
- [`88e780b`](https://github.com/maicol07/shellgate/commit/88e780ba6a60e7277f929db7f89952fe7b2cbc5e) ✨ show and search the public IP and the site of a system
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/4095955d8a4d1c32d27a44d5ba08ef3570bf459d"><code>4095955</code></a> ✨ create, change and delete the categories</summary>

  > As in XPipe: what is inside a connection follows it to another category,
  > and what is in a deleted category goes to the one above. The menu also
  > shows the categories without connections.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/67b563a61f19a35fa44c23b362f5da5ac1cb7d0c"><code>67b563a</code></a> ✨ add, change and delete the services of XPipe</summary>

  > From the ports of an SSH server or of a container. The browser opens the
  > protocol and the path that the service says. A service with a command
  > keeps it, but Shellgate never runs it.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/fb8b053c0b128de388b308ac4a93438596a59c99"><code>fb8b053</code></a> <b>app:</b> 💬 say why a vault is read-only</summary>

  > Without a clone the buttons to change it are hidden: the list now tells
  > what to add, and opens the settings.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/a004262f3970a971f113b020ddad7cc0f4289d75"><code>a004262</code></a> <b>app:</b> 💫 animate the submenus of the menus</summary>

  > They slide and fade in, and fade out, as the first level does. The change is in the fork of gpui-winui (upstream PR #95).

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/ac0351067b6cfd94f12a958ea85d256dc90aa3ca"><code>ac03510</code></a> <b>app:</b> ✨ edit a category from its header in the list</summary>

  > A pencil on the header, and the entries to change and delete the category
  > in its context menu.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/ae48e2087d602b1b6a63e0fd931c628e48dd349e"><code>ae48e20</code></a> ✨ choose the icon of categories, connections and services</summary>

  > From the site, from Google or DuckDuckGo, or from a file. The form shows
  > it before saving, and the image is kept in the vault.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/5e693eb5131045d0199b88c860eda8da3f24f713"><code>5e693eb</code></a> ✨ show CPU, memory and disk in the overview of a system</summary>

  > Live, over one connection that lasts a minute after leaving the page. They
  > start by themselves over SSH and WSL, unless the setting is off, and with a
  > button for containers, pods and SSM.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/39ae9ccd9da4072f1279a9cd34bb4c6220ec7cc3"><code>39ae9cc</code></a> <b>app:</b> ✨ refresh AWS, Kubernetes and Docker automatically</summary>

  > At the start and every 5 minutes, only those that have already answered
  > once. A setting turns it off.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/cfe69102c295a7968d14f5db802618cb11d0ae2d"><code>cfe6910</code></a> ✨ use the default identity of a category for the EC2 instances</summary>

  > It is the field of XPipe, and the categories inside follow it. The image of
  > an instance no longer means `ec2-user` when its name says nothing.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/341313abf3e960995e34967b63838b52a3a555e4"><code>341313a</code></a> ✨ choose a default identity for the instances of an AWS profile</summary>

  > From the menu of its line. XPipe has no such field, so it is kept in
  > `shellgate/groups.json` of the vault.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/8525031570cc0a8013fff3f48e2176817dda0f4b"><code>8525031</code></a> <b>app:</b> ✨ dock the terminal in a tab of the window</summary>

  > The Windows Terminal window of the app is owned by ours, without borders,
  > and can be moved out and back. A setting turns it off.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/4f774437b2ca2e713f134adb4d48052c85924720"><code>4f77443</code></a> ✨ manage the identities of the vault and of the teams</summary>

  > A page adds, changes and deletes them, with their icons. Those of the
  > vault are written as XPipe does, with their secrets encrypted.
  >
  > A team can share where 1Password has the password of an identity, never
  > the password. Each member approves the reference and the systems that
  > receive it before anything is read; a change asks again.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/cec355b8eef55e622f247d83c43067757393a4d3"><code>cec355b</code></a> <b>app:</b> ✨ warn when other terminals may join the docked one</summary>

  > Windows Terminal can open new instances as tabs of the last window, and
  > does not leave out the docked one. The settings say so, and open its file.

  </details>
- [`fb2b31b`](https://github.com/maicol07/shellgate/commit/fb2b31b8496a68c0c8c096406f5fef4b1376642a) **cli:** ✨ find the connections by public IP and site
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/28abf4708c1606b5601c7952975567607cc6d6fd"><code>28abf47</code></a> ✨ say when a refresh waits for the sign-in to AWS</summary>

  > In the CLI and in the TUI, where the refreshes can also be stopped.

  </details>
- [`0c9fc6f`](https://github.com/maicol07/shellgate/commit/0c9fc6fac5268c4311dcf854e43391d245a008ef) **tui:** 🚸 start from the search
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/03ba1f45a03ae2ea417f2e396f8c0cfe78947d6e"><code>03ba1f4</code></a> <b>tui:</b> ✨ show CPU, memory and disk of a system</summary>

  > Only when the user asks, and as long as the window is open.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/613dfe5aca7dd757c76377e6af71eab4023a6bd3"><code>613dfe5</code></a> <b>cli:</b> ✨ manage identities, categories and services</summary>

  > Also those of the teams, with the approval of the passwords that they
  > share, the icons of all of them, and what agents see by default.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/2391db8a81a62ee53d26336f151a0466b0d4fa81"><code>2391db8</code></a> <b>tui:</b> ✨ manage identities, categories and services</summary>

  > Also those of the teams, with the approval of the passwords that they
  > share, the icons of all of them, and what agents see by default.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/dc908cb86e8d4f678d4fe34ad83acec21bebf7da"><code>dc908cb</code></a> ✨ open connections in the other terminals of XPipe</summary>

  > WezTerm, Alacritty, Tabby, Warp, Wave, the console of Windows and a custom
  > command can be chosen in the settings of the app and of the TUI. Windows
  > Terminal stays the default, and the only one that can be docked.
  >
  > MobaXterm, SecureCRT and Xshell are left out: they need an SSH server on
  > this PC.

  </details>

### 🐛 Bug Fixes

- <details><summary><a href="https://github.com/maicol07/shellgate/commit/45cf62bc940bf6a3e48bc6ea93d7fde85d504b24"><code>45cf62b</code></a> 🔒 bind passwords to approved hosts and isolate vaults</summary>

  > Local passwords are sent only to the hosts seen when they were chosen.
  > Entries cannot refer to another vault, ids are validated, and a chain of
  > gateways always ends.

  </details>
- [`a5eb095`](https://github.com/maicol07/shellgate/commit/a5eb095a24edafc6f6238764fef77ef3e29d6332) 🔒️ distrust ids and configuration paths of other systems
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/ea13345b30621a27b13e1bb637463ce48598355e"><code>ea13345</code></a> <b>core:</b> 🔒️ keep Shellgate&#x27;s folders private to the user</summary>

  > OpenSSH refuses a configuration that other accounts can change, and %APPDATA% may hand down their access.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/e924e2f9c5ec92ca60fcdb95a8100f52a419338b"><code>e924e2f</code></a> <b>app:</b> 💄 centre the buttons of the window in the title bar</summary>

  > The bar has the height of the tabs, instead of a taller one that was cut.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/cc38d581f8449e436aa8253ec563ac5f69318311"><code>cc38d58</code></a> 🐛 ask for one sign-in to AWS for all the profiles that share it</summary>

  > Each profile opened a page of its own in the browser, and nothing told what
  > the refresh was waiting for. Now it says so, and it can be cancelled.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/51dba914c0aa1cfc4cc01b30fae611d6aa5a69a0"><code>51dba91</code></a> 🐛 accept the keys of an EC2 already known by another name</summary>

  > The vault has the name that AWS gives, but the user may have accepted the
  > key for the public IP or for a name of their own. Those keys are copied in
  > a second file of known hosts: `ssh` still checks them.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/73a623309971a12316c218b8b26595d4ba21c491"><code>73a6233</code></a> 🔒️ tie the approval of a password to the gateways too</summary>

  > A password was given to `user@host:port` by any way. Whoever writes in a
  > vault could put a gateway of their own in front of a server not known
  > yet, and answer in its place. Passwords already chosen for systems
  > behind a gateway have to be confirmed once.
  >
  > A host of `~/.ssh/config` named like the alias of another connection is
  > refused, and so is a gateway with a port or brackets in its name: the
  > name would not tell where it goes.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/659bc27c7c8662df3275f8161811a158e363b69d"><code>659bc27</code></a> 🐛 open the page of a port as its service says</summary>

  > The CLI and the TUI ignored the protocol and the path of the services of
  > XPipe. One with a command is not opened: only XPipe runs it.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/8517d8fbb1cb4aba95d926968da0f5f6690babbe"><code>8517d8f</code></a> <b>tui:</b> 🐛 follow the setting of the automatic refresh</summary>

  > It can be changed from the settings of the TUI too.

  </details>
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/2870e57da6aa3f647ca54a313a9e0028f8a91f04"><code>2870e57</code></a> 🔒️ do not give a password to another system of the same name</summary>

  > `ssh` asks for the password of `user@host`, without the port or the way.
  > When several systems of a chain have that name, all of them must be
  > allowed to receive the same password, or the user is asked.

  </details>

### ⚡ Performance Improvements

- <details><summary><a href="https://github.com/maicol07/shellgate/commit/d0bb2a3317063f959ce0f6524e7712d538e4b000"><code>d0bb2a3</code></a> ⚡️ read the vaults faster</summary>

  > One Git program instead of two for the address of a repository, entries
  > read by several threads, and no new reading after a sync that brought
  > nothing.

  </details>

### ♻️ Code Refactoring

- [`6808bbf`](https://github.com/maicol07/shellgate/commit/6808bbfd1b8f60ea2bee11ea74ef825bc51919ab) ♻️ use jiff and tempfile instead of own code

### 📝 Docs changes

- [`5def330`](https://github.com/maicol07/shellgate/commit/5def330017725ab9d277e8a493270ae41071a859) 📝 add the project plan and rules
- [`216b19a`](https://github.com/maicol07/shellgate/commit/216b19aede43b4f9ee5c8413fbde5150ff123e85) 📝 record the outcome of phase 2
- [`b7cfb20`](https://github.com/maicol07/shellgate/commit/b7cfb2081a5e565a48d1fb540f3dfd3c4866aeb9) 📝 record the outcome of phase 3
- [`4250373`](https://github.com/maicol07/shellgate/commit/4250373ed809dc728896fb8522c625af47815822) 📝 record the outcome of phase 4
- [`a078531`](https://github.com/maicol07/shellgate/commit/a0785317dbbca94139946d837abde0c5f900fddc) 📝 record the first part of phase 5
- [`1e2547a`](https://github.com/maicol07/shellgate/commit/1e2547aaff193cdf66bee782ee91629a5fe4ac69) 📝 describe tunnels, shells and scripts
- [`a038af5`](https://github.com/maicol07/shellgate/commit/a038af5def11a030d0aa8c52fe74b5384fd71b19) 📝 describe several systems, environments and icons
- [`11cc3ba`](https://github.com/maicol07/shellgate/commit/11cc3bae1ce402501ebd450e2c640cf24d213fa7) 📝 describe the WSL agent and the installer
- [`2dfee8a`](https://github.com/maicol07/shellgate/commit/2dfee8adf75fe66cf429a7fa1ef33130022003c3) 📝 describe the terminal interface and the MCP server
- [`cb25c0c`](https://github.com/maicol07/shellgate/commit/cb25c0cb1822c140ac901cd4a05c6c163aec9903) 🌐 translate the plan and the rules into English
- [`1081a77`](https://github.com/maicol07/shellgate/commit/1081a77842819589a518cca49372ad2a582b2656) 📝 describe the vault of a team
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/e97d893c4d587bc52e347a99865fe7f68bdee2c5"><code>e97d893</code></a> 📝 update the rule about the fork of gpui-winui</summary>

  > The branch of the title bar has the name used by its pull request, and
  > `combined` must stay because the build needs it.

  </details>
- [`e48c12a`](https://github.com/maicol07/shellgate/commit/e48c12ae30c782a1f9379779003ad5afbb72b275) 📝 add the README
- [`6f6d52d`](https://github.com/maicol07/shellgate/commit/6f6d52d61901d924827c0ab478da73eb478217e7) 📄 license under Apache 2.0
- [`871d329`](https://github.com/maicol07/shellgate/commit/871d329bf6e52b4bde4a5a73bd3dc2f47ed357ba) 📝 list the terminals in the README
- [`2ac3c7e`](https://github.com/maicol07/shellgate/commit/2ac3c7e49851353f67d2e2029329fb61ae73f48a) 📝 plan the macOS and Linux versions

### 👷 Building scripts changes

- [`48951fd`](https://github.com/maicol07/shellgate/commit/48951fd03345c88d7b12a0c02ec86ba8e3fd4948) 📦 add the icon and the installer
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/360bef5071584dec6744aa5aab3294813f12b821"><code>360bef5</code></a> 🔥 add a script for the hot reload of the app</summary>

  > It needs a corrected dx, as dx-fixed in the PATH, until the fix of
  > DioxusLabs/dioxus#5967 is released.

  </details>
- [`514a650`](https://github.com/maicol07/shellgate/commit/514a650f065f32bd731191daecad3888f1dda0b8) 🔧 check out every text file with LF
- <details><summary><a href="https://github.com/maicol07/shellgate/commit/f05f9c416259d2ac2207702718d29e2df8ad3a2c"><code>f05f9c4</code></a> <b>deps:</b> Bump sha2 from 0.10.9 to 0.11.3</summary>

  > Bumps [sha2](https://github.com/RustCrypto/hashes) from 0.10.9 to 0.11.3.
  > - [Commits](https://github.com/RustCrypto/hashes/compare/sha2-v0.10.9...sha2-v0.11.3)
  >
  > ---
  > updated-dependencies:
  > - dependency-name: sha2
  >   dependency-version: 0.11.3
  >   dependency-type: direct:production
  >   update-type: version-update:semver-minor
  > ...

  </details>

### 👷 CI changes

- [`4a0a0e9`](https://github.com/maicol07/shellgate/commit/4a0a0e9a4ff2e2a29a27dcbaad5be71b6461c3a4) 👷 check, release and build the installer on GitHub
- [`62f46ed`](https://github.com/maicol07/shellgate/commit/62f46ed5da70fc5577a713d4e512a3e5b0050eeb) 💚 give the tests a git identity
- [`f2b2c38`](https://github.com/maicol07/shellgate/commit/f2b2c38b5313e453cc7f24f912ab957cf7c2ac2c) 🔧 keep the versions of GPUI out of Dependabot
- [`0178682`](https://github.com/maicol07/shellgate/commit/0178682b71130f65dd00618a167338fae5305f4e) 🔧 keep resvg at the version of GPUI

### Other changes

- [`e8f3749`](https://github.com/maicol07/shellgate/commit/e8f37494d7e0dbb03ef8a87a3383b0b103dbbefd) 🔧 add the OpenIDEA project icon and ignore per-user state

