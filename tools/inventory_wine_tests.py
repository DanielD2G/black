"""Índice estático de fuentes C declaradas en los Makefile de pruebas de Wine."""
import posixpath
import re
import tarfile

from inventory_wine import PATH_TESTS

ENTRY = re.compile(r"^[ \t]*START_TEST[ \t]*\([ \t]*(\w+)[ \t]*\)")
SUBSETS = {
    PATH_TESTS[0]: "tools/check-wine-paths:50 reutiliza 137 vectores de Append, Combine y RemoveFileSpec.",
    PATH_TESTS[1]: "tools/check-wine-paths:64 reutiliza 98 vectores de ExpandEnvironmentStringsW y A.",
}


def collect(path):
    """Lee el tar ya verificado por inventory_wine.sources sin ejecutar ni extraer suites."""
    sources, makefiles = {}, {}
    with tarfile.open(path, "r|gz") as tar:
        for member in tar:
            name = member.name.partition("/")[2]
            if not member.isfile() or "/tests/" not in name or not name.endswith(("/Makefile.in", ".c")):
                continue
            if name in sources or name in makefiles or member.size > 4 << 20:
                raise ValueError(f"Miembro inesperado de Wine: {name}")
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
                raise ValueError(f"{makefile}: falta la fuente {source}")
            entry = sources[source]
            if source in SUBSETS:
                status = "vector_subset"
                evidence = SUBSETS[source] + " No se ejecuta la suite de Wine."
            elif entry:
                status = "not_run"
                evidence = "Entrada textual de Wine sin ejecución. No se evalúan condiciones de compilación."
            else:
                status = "no_entry"
                evidence = "Fuente C declarada sin START_TEST al inicio de línea. Sin ejecución."
            rows.append(dict(module=fields["TESTDLL"], status=status, entry=entry,
                             source=source, makefile=makefile, evidence=evidence))
    unlisted = sources.keys() - {row["source"] for row in rows}
    if unlisted:
        raise ValueError(f"Fuentes de Wine sin módulo de pruebas: {sorted(unlisted)}")
    return sorted(rows, key=lambda row: (row["module"], row["source"]))
