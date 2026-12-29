"""Static index of the C sources declared in Wine's test Makefiles."""
import posixpath
import re
import tarfile

from inventory_wine import PATH_TESTS

ENTRY = re.compile(r"^[ \t]*START_TEST[ \t]*\([ \t]*(\w+)[ \t]*\)")
SUBSETS = {
    PATH_TESTS[0]: "tools/check-wine-paths:50 reuses 137 vectors of Append, Combine and RemoveFileSpec.",
    PATH_TESTS[1]: "tools/check-wine-paths:64 reuses 98 vectors of ExpandEnvironmentStringsW and A.",
}


def collect(path):
    """Read the tar already verified by inventory_wine.sources without running or extracting suites."""
    sources, makefiles = {}, {}
    with tarfile.open(path, "r|gz") as tar:
        for member in tar:
            name = member.name.partition("/")[2]
            if not member.isfile() or "/tests/" not in name or not name.endswith(("/Makefile.in", ".c")):
                continue
            if name in sources or name in makefiles or member.size > 4 << 20:
                raise ValueError(f"Unexpected Wine member: {name}")
            text = tar.extractfile(member).read().decode("utf-8", "replace")
            if name.endswith(".c"):
                sources[name] = ", ".join(
                    f"START_TEST({match[1]}):{n}"
                    for n, line in enumerate(text.splitlines(), 1) if (match := ENTRY.match(line))
                )
            else:
                makefiles[name] = dict(re.findall(
                    r"^(TESTDLL|PARENTSRC|SOURCES)[ \t]*=[ \t]*(.*)$",
                    text.replace("\\\n", " "), re.M
                ))

    rows = []
    for makefile, fields in makefiles.items():
        folder = posixpath.dirname(makefile)
        for filename in fields["SOURCES"].split():
            if not filename.endswith(".c"):
                continue
            source = posixpath.join(folder, filename)
            if source not in sources and "PARENTSRC" in fields:
                source = posixpath.normpath(posixpath.join(folder, fields["PARENTSRC"], filename))
            if source not in sources:
                raise ValueError(f"{makefile}: missing source {source}")
            entry = sources[source]
            if source in SUBSETS:
                status = "vector_subset"
                evidence = SUBSETS[source] + " The Wine suite is not run."
            elif entry:
                status = "not_run"
                evidence = "Textual Wine entry, not run. Build conditions are not evaluated."
            else:
                status = "no_entry"
                evidence = "Declared C source without START_TEST at the start of a line. Not run."
            rows.append(dict(module=fields["TESTDLL"], status=status, entry=entry,
                             source=source, makefile=makefile, evidence=evidence))
    unlisted = sources.keys() - {row["source"] for row in rows}
    if unlisted:
        raise ValueError(f"Wine sources without a test module: {sorted(unlisted)}")
    return sorted(rows, key=lambda row: (row["module"], row["source"]))
