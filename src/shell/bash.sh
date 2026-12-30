# shellcheck shell=bash
# ShellGame integration for bash: `bash --rcfile <this file> -i`; the contract is in src/shell/mod.rs.
# Must stay bash 3.2 compatible (no associative arrays, mapfile, ${x,,}, &>>, |&). Functions use
# `cmd || rc=$?`, not `cmd; rc=$?`, so they keep working when the player has run `set -e`.

# Features that would interfere with the game. HISTFILE: the player's ~/.bashrc is not read, so bash
# would cut their history file to its default size; without it the history stays in memory.
unset PROMPT_COMMAND HISTFILE
# An alias from the system's bashrc would be expanded in the definition of a function of that name.
unalias cd pwd chmod shellgame 2>/dev/null || true
set +o histexpand
shopt -u checkwinsize 2>/dev/null || true
shopt -s globasciiranges 2>/dev/null || true

__shellgame_decode() {
    printf '%s' "$1" | base64 --decode
}

# Runs one directive: <stderr file> <version> <verb> [<base64 argument>...]. A closed set, never eval.
__shellgame_eval() {
    local stderr_file="$1" version="${2-}" verb="${3-}" name value
    [ "$#" -ge 3 ] && [ "$version" = v1 ] || return 2
    shift 3
    case "$verb:$#" in
        cd:1)
            value="$(__shellgame_decode "$1")" || return 2
            builtin cd -- "$value" || return
            ;;
        export:2)
            name="$(__shellgame_decode "$1")" || return 2
            value="$(__shellgame_decode "$2")" || return 2
            [[ "$name" =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]] || return 2
            export "$name=$value"
            ;;
        exit:0)
            command rm -f "$stderr_file"
            # With a stopped job bash refuses the first `exit` and only warns; the second one leaves.
            # To shellcheck every `exit` is final, which makes the second one look unreachable.
            # shellcheck disable=SC2317
            builtin exit 0 2>/dev/null || builtin exit 0
            ;;
        *)
            return 2
            ;;
    esac
}

# Records that the player used `pwd`, for the levels that ask for it. The workspace is only ever
# supplied by the game; never guess it.
pwd() {
    local rc=0
    builtin pwd "$@" || rc=$?
    [ "$rc" -eq 0 ] && [ -d "${SHELLGAME_WORKSPACE:-}" ] && command touch "$SHELLGAME_WORKSPACE/.pwd_used"
    return "$rc"
}

# The one `cd` hook for every level: the binary decides. Status 3 blocks; any other status, a crash
# or a missing binary allows the move, so a broken hook can never lock the player in.
cd() {
    local before="$PWD" rc=0
    "$SHELLGAME_BIN" cd-hook pre "$before" "${OLDPWD:-}" -- "$@" || rc=$?
    [ "$rc" -eq 3 ] && return 1
    rc=0
    builtin cd "$@" || rc=$?
    [ "$rc" -eq 0 ] && { "$SHELLGAME_BIN" cd-hook post "$before" "$PWD" -- "$@" >/dev/null 2>&1 || true; }
    return "$rc"
}

# A typed chmod outside /tmp is refused (status 3); anything else, also a broken binary, runs it.
chmod() {
    local rc=0
    command "$SHELLGAME_BIN" guard -- "$@" || rc=$?
    [ "$rc" -eq 3 ] && return 1
    command chmod "$@"
}

# Runs the binary with stderr captured, then replays it: directive lines are executed, the rest is
# passed on unchanged. The arguments come from the player, so shellcheck sees none.
# shellcheck disable=SC2120
shellgame() {
    local stderr_file line payload cr exit_code=0
    local -a words
    # A carriage return made by printf: a literal one would garble `type shellgame` on screen.
    printf -v cr '\r'

    # Only the shell that sourced this file can follow directives. In a child bash or a subshell
    # (`shellgame reset | less`) the binary runs without SHELLGAME_REPLAY, by which it knows.
    if [ "${__shellgame_here-}" != "$BASH_SUBSHELL" ]; then
        "$SHELLGAME_BIN" "$@"
        return
    fi

    # The test catches a file this shell cannot use (`umask 777`), a failed mktemp a broken PATH.
    if ! { stderr_file="$(command mktemp)" && [ -r "$stderr_file" ] && [ -w "$stderr_file" ]; }; then
        printf '%s\n' "Herní shell je rozbitý (změnili jste PATH nebo umask?). Ukončete ho příkazem exit a hru spusťte znovu." >&2
        return 1
    fi

    # `>|`: a plain `>` onto the file mktemp made fails after the player's `set -o noclobber`.
    SHELLGAME_REPLAY=1 "$SHELLGAME_BIN" "$@" 2>|"$stderr_file" || exit_code=$?

    # `exit` removes the file while it is read; the open descriptor stays valid.
    # shellcheck disable=SC2094
    while IFS= read -r line || [ -n "$line" ]; do
        line="${line%"$cr"}" # exactly one CR; stderr is otherwise replayed as it is
        if [[ "$line" == __SHELLGAME_EXEC__* ]]; then
            # Split on single spaces, never evaluate. The sentinel space keeps an empty last argument.
            payload="${line#__SHELLGAME_EXEC__} "
            words=()
            while [ -n "$payload" ]; do
                words[${#words[@]}]="${payload%% *}"
                payload="${payload#* }"
            done
            __shellgame_eval "$stderr_file" "${words[@]}" || true
        else
            printf '%s\n' "$line" >&2
        fi
    done < "$stderr_file"

    command rm -f "$stderr_file"
    return "$exit_code"
}

# Sets COMPREPLY to the lines a command prints, one word each, spaces kept (bash 3.2 has no mapfile).
__shellgame_reply() {
    local word
    COMPREPLY=()
    while IFS= read -r word; do COMPREPLY+=("$word"); done < <("$@")
}

_shellgame_completions() {
    local cur="${COMP_WORDS[COMP_CWORD]}" opts="--help"
    if [ "$COMP_CWORD" -eq 1 ]; then
        case "$cur" in
            -*) ;;
            *) opts="hint submit status reset show levels resume remove exit update" ;;
        esac
    else
        case "${COMP_WORDS[1]}" in
            submit)
                # A slash after a directory, quotes for odd names; bash 3.2 has no compopt.
                compopt -o filenames 2>/dev/null || true
                __shellgame_reply compgen -f -- "$cur"
                return 0
                ;;
            hint) opts="-r --repeat --help" ;;
            remove) opts="--yes --help" ;;
        esac
    fi
    __shellgame_reply compgen -W "$opts" -- "$cur"
}
complete -F _shellgame_completions shellgame

# Child bash processes can call `shellgame` too (SHELLGAME_BIN is exported by the launcher), but the
# variable, which is not exported, tells the function that it is not in this shell any more.
__shellgame_here=$BASH_SUBSHELL
export -f shellgame

# Autostart: last, so that everything above is defined.
if [ -z "${SHELLGAME_AUTO_STARTED:-}" ]; then
    export SHELLGAME_AUTO_STARTED=1
    shellgame
    unset SHELLGAME_PENDING
fi
