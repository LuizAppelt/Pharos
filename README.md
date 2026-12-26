# Pharos

**Pharos** é uma Dynamic Island modular para Windows em **100% Rust puro + [`anomalyco/rune`](https://github.com/anomalyco/rune)** (renderização nativa em GPU `wgpu`/Dx12, zero WebView), desenhada para telas **OLED (`#000000`)** com opção de **Modo Claro**.

## Destaques
- **Notch colado no topo** sem bordas coloridas duras — feedback vivo via **blur difuso colorido** com animação de **farol em 2 passadas** (a 1ª varre o feixe de luz, a 2ª preenche o halo).
- **Orbe 3D vivo** com brilho especular acompanhando o ponteiro do mouse e cor própria por agente de IA (**Claude Code**, **Antigravity**, **Codex**, **Cursor**, **Gemini CLI**, **OpenCode**).
- **Barras de Pulso (Equalizer)** para Spotify / Windows Media com letras sincronizadas (`.lrc` via LRCLIB) e tradução automática para português (`pt-BR`).
- **Barra de 7 ícones finos + pontinho ativo** com abas 100% dedicadas:
  1. **Agentes** (`crates/ilha-agents` + binário `ilha-hook` fail-open com aprovação interativa na ilha, risco de comando, contexto `%`, tokens/custo e foco Win32)
  2. **GitHub** (`crates/ilha-github`: branch local, PRs, CI/Actions, reviews, notificações)
  3. **Clipboard** (`crates/ilha-clipboard`: histórico SQLite local com escudo contra gerenciadores de senha)
  4. **Bandeja / Shelf** (`crates/ilha-shelf`: drag-and-drop nativo, referências sem duplicar, `.jxl`, Pin, `CF_HDROP`, copiar `@paths` e empacotar `.zip`)
  5. **Mídia & Letras** (`crates/ilha-media`)
  6. **Captura & OCR** (`crates/ilha-capture`: captura de tela/janela, anotações, OCR nativo offline do Windows e GIF)
  7. **Configurações** (`crates/ilha-core`: tema OLED Escuro / Modo Claro e liga/desliga de cada módulo em `~/.ilha/config.toml`)

## Como rodar

```powershell
# Clonar o repositório já com o submódulo anomalyco/rune
git clone --recursive https://github.com/LuizAppelt/Pharos.git
cd Pharos

# Abrir o Pharos em modo demo (dados preenchidos em todas as abas)
cargo run --bin pharos -- --demo

# Abrir o Pharos em modo real (IPC 127.0.0.1:47821 + serviços locais)
cargo run --bin pharos

# Instalar hooks do Claude Code e Antigravity (use --dry-run para pré-visualizar)
cargo run --bin ilha-hook -- install --dry-run
cargo run --bin ilha-hook -- install

# Rodar todos os testes do workspace
cargo test --workspace
```
