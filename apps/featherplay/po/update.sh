#!/usr/bin/env bash
# Regenerates the translation template, po/featherplay.pot, from the sources, and updates the
# languages from it. Run it after adding, changing or removing a translatable string:
#   apps/featherplay/po/update.sh
#
# 1. Extract .tr("…"), tr!(…) and trn!(…) with Perl (Git for Windows ships it).
#    Mark a new label passed indirectly to .tr(label) as /* tr */ "Label" in its table.
# 2. Merge the template into each language when GNU gettext is installed.
# 3. Regenerate the test language, po/qps-ploc, with every string in brackets.
# Pass --check to verify the texts of both generated files without writing anything. It
# ignores moved references and also checks the maintained Brazilian Portuguese translation.

set -euo pipefail
shopt -s nullglob
cd "$(dirname "$0")/.."

pot=po/featherplay.pot
pseudo=po/qps-ploc/LC_MESSAGES/featherplay.po
case ${1:-} in
    --check|'') ;;
    *) echo "usage: update.sh [--check]" >&2; exit 2 ;;
esac

# The entries in one order, without the places they're used.
texts() {
    tr -d '\r' | perl -e '
        local $/ = "";
        print sort map { s/^#:.*\n//mg; s/\n*\z/\n\n/; $_ } <>;
    '
}

# 1. Rust: the header, then one entry per (context, id), with every place it's used.
# A loop rather than `mapfile`, which macOS's bash 3.2 doesn't have.
rust=()
while IFS= read -r f; do rust+=("$f"); done < <(find src ../../crates/*/src -name '*.rs' | LC_ALL=C sort)
template=$(perl -e '
    my $str = qr/"((?:[^"\\]|\\.)*)"/s;
    my (%refs, @order, %plural, %known, %marked);
    # Labels in tables and match arms reach .tr(label) indirectly. Retain existing
    # context-free labels while their literals are still present in the app.
    my $pot = shift;
    if (-f $pot) {
        open my $old, "<:crlf", $pot or die "$pot: $!";
        local $/ = "";
        while (<$old>) {
            next if /^msgctxt |^msgid_plural /m;
            if (/^msgid (".*"(?:\n".*")*)/m) {
                my $id = $1;
                $id =~ s/^"|"$|"\n"//g;
                $known{$id} = 1 if length $id;
            }
        }
    }
    for my $file (@ARGV) {
        open my $fh, "<:raw", $file or die "$file: $!";
        local $/;
        my $src = <$fh>;
        close $fh;
        # Comment lines (doc comments show the macros) are blanked, keeping the line count.
        $src =~ s{^[ \t]*//[^\n]*}{}mg;
        my $app = $file !~ m{^\.\./};
        # A .tr(if …) or .tr(match …) may contain nested calls. Match balanced
        # parentheses, ignoring any inside strings, then collect branch literals.
        my $args = qr/(\((?:[^()"]++|"(?:[^"\\]|\\.)*"|(?-1))*\))/;
        while ($src =~ /\.tr(?=\(\s*(?:if|match)\b)$args/g) {
            my $branches = $1;
            while ($branches =~ /(?:\{|=>)\s*$str/g) {
                $known{$1} = 1;
            }
        }
        my $call = qr/(?:(?<![A-Za-z0-9_])trn?!|\.tr)\(|\/\*\s*tr\s*\*\/(?:\s*\{)?/;
        if ($app && $file =~ m{/preferences[./]}) {
            $call = qr/$call|\brow\(|\.(?:text|more)\(/;
        }
        while ($src =~ /$call\s*$str\s*(?:=>\s*$str\s*)?(?:\|\s*$str)?|$str/g) {
            next if defined $4 && !$app;
            my ($ctx, $id) = defined $2 ? ($1, $2) : ("", $1 // $4);
            my $line = 1 + (substr($src, 0, $-[0]) =~ tr/\n//);
            my $key = "$ctx\x{1}$id";
            $marked{$key} = 1 unless defined $4;
            push @order, $key unless $refs{$key};
            push @{ $refs{$key} }, "$file:$line";
            $plural{$key} = $3 if defined $3;
        }
    }
    print "msgid \"\"\nmsgstr \"\"\n";
    print "\"Project-Id-Version: featherplay\\n\"\n";
    print "\"MIME-Version: 1.0\\n\"\n";
    print "\"Content-Type: text/plain; charset=UTF-8\\n\"\n";
    print "\"Content-Transfer-Encoding: 8bit\\n\"\n";
    print "\"Language: \\n\"\n";
    print "\"Plural-Forms: nplurals=2; plural=(n != 1);\\n\"\n";
    for my $key (@order) {
        my ($ctx, $id) = split /\x{1}/, $key, 2;
        next unless $marked{$key} || $known{$id};
        print "\n#: ", join(" ", @{ $refs{$key} }), "\n";
        print "msgctxt \"$ctx\"\n" if $ctx ne "";
        print "msgid \"$id\"\n";
        if (defined $plural{$key}) {
            print "msgid_plural \"$plural{$key}\"\nmsgstr[0] \"\"\nmsgstr[1] \"\"\n";
        } else {
            print "msgstr \"\"\n";
        }
    }
' "$pot" "${rust[@]}")
if [[ ${1:-} == --check ]]; then
    diff -u --label "$pot" --label sources <(texts < "$pot") <(printf '%s\n' "$template" | texts)
    # Report missing pt-BR translations without failing contributions,
    # including both forms of a plural, regardless of line wrapping or order.
    perl -e '
        local $/ = "";
        my %needed;
        for my $file (@ARGV) {
            open my $fh, "<:crlf", $file or do { warn "$file: $!\n"; next };
            while (<$fh>) {
                s/"\n"//g;
                next unless /^msgid ".+"$/m;
                my $key = join "\n", /^(msg(?:ctxt|id|id_plural) ".*")$/mg;
                if ($file eq $ARGV[0]) {
                    $needed{$key} = 1;
                    next;
                }
                next if /^#,.*\bfuzzy\b/m;
                next unless /^msgid_plural /m
                    ? /^msgstr\[0\] ".+"$/m && /^msgstr\[1\] ".+"$/m
                    : /^msgstr ".+"$/m;
                delete $needed{$key};
            }
        }
        warn "Missing pt-BR translations:\n", join("\n", sort keys %needed), "\n" if %needed;
    ' "$pot" po/pt-BR/LC_MESSAGES/featherplay.po
else
    printf '%s\n' "$template" > "$pot"
fi

# 2. The languages.
for po in po/*/LC_MESSAGES/featherplay.po; do
    [[ ${1:-} == --check ]] && break
    case "$po" in po/qps-ploc/*) continue ;; esac
    if command -v msgmerge >/dev/null; then
        msgmerge --quiet --update --backup=none "$po" "$pot"
    else
        echo "update.sh: msgmerge (GNU gettext) not found; update $po from the template in a translation tool." >&2
    fi
done

# 3. The test language: each msgstr is its msgid (or plural) in brackets.
bracketed=$(perl -e '
    local $/ = "";
    open my $fh, "<:crlf", $ARGV[0] or die "$ARGV[0]: $!";
    my @blocks = <$fh>;
    close $fh;
    shift @blocks; # the template header
    print "msgid \"\"\nmsgstr \"\"\n";
    print "\"Project-Id-Version: featherplay\\n\"\n";
    print "\"MIME-Version: 1.0\\n\"\n";
    print "\"Content-Type: text/plain; charset=UTF-8\\n\"\n";
    print "\"Content-Transfer-Encoding: 8bit\\n\"\n";
    print "\"Language: qps-ploc\\n\"\n";
    print "\"Plural-Forms: nplurals=2; plural=(n != 1);\\n\"\n";
    print "\"X-Language-Name: Test language [qps-ploc]\\n\"\n";
    for my $block (@blocks) {
        $block =~ s/\r//g;
        my (%field, $name, @keep);
        for my $line (split /\n/, $block) {
            if ($line =~ /^(msg\S+) "(.*)"$/) {
                $name = $1;
                $field{$name} = $2;
            } elsif ($line =~ /^"(.*)"$/ && defined $name) {
                $field{$name} .= $1;
            } elsif ($line =~ /^#/) {
                push @keep, $line;
                next;
            }
            push @keep, $line unless ($name // "") =~ /^msgstr/;
        }
        print "\n", join("\n", @keep), "\n";
        if (exists $field{msgid_plural}) {
            print "msgstr[0] \"[$field{msgid}]\"\nmsgstr[1] \"[$field{msgid_plural}]\"\n";
        } else {
            print "msgstr \"[$field{msgid}]\"\n";
        }
    }
' "$pot")
if [[ ${1:-} == --check ]]; then
    diff -u --label "$pseudo" --label "from $pot" <(texts < "$pseudo") <(printf '%s\n' "$bracketed" | texts)
else
    mkdir -p "$(dirname "$pseudo")"
    printf '%s\n' "$bracketed" > "$pseudo"
fi

echo "update.sh: $(grep -c '^msgid "' "$pot") entries in $pot (with the header)"
