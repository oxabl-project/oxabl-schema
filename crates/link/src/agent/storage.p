/* A name that OpenEdge allows: a letter, then letters, digits and # $ % & - _. */
FUNCTION isObjectName RETURNS LOGICAL (INPUT pcName AS CHARACTER):
    IF pcName = ? OR pcName = "" OR LENGTH(pcName) > 32 THEN RETURN FALSE.
    IF INDEX("abcdefghijklmnopqrstuvwxyz", LC(SUBSTRING(pcName, 1, 1))) = 0 THEN RETURN FALSE.
    RETURN TRIM(pcName, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_#$%&") = "".
END FUNCTION.

/* The name of the primary index of a table, by the metaschema. */
FUNCTION primaryIndex RETURNS CHARACTER (INPUT pcTable AS CHARACTER):
    DEFINE VARIABLE hFile  AS HANDLE    NO-UNDO.
    DEFINE VARIABLE hIndex AS HANDLE    NO-UNDO.
    DEFINE VARIABLE cName  AS CHARACTER NO-UNDO INITIAL "".

    ASSIGN hFile = dbBuffer("_File") hIndex = dbBuffer("_Index").
    IF hFile = ? OR hIndex = ? THEN RETURN "".
    hFile:FIND-FIRST("WHERE _File-name = " + QUOTER(pcTable), NO-LOCK) NO-ERROR.
    IF hFile:AVAILABLE THEN DO:
        hIndex:FIND-FIRST("WHERE RECID(_Index) = "
                          + STRING(hFile:BUFFER-FIELD("_Prime-Index"):BUFFER-VALUE), NO-LOCK) NO-ERROR.
        IF hIndex:AVAILABLE THEN cName = hIndex:BUFFER-FIELD("_Index-Name"):BUFFER-VALUE.
    END.
    DELETE OBJECT hFile.
    DELETE OBJECT hIndex.
    RETURN cName.
END FUNCTION.

/* The words after -C of the proutil line of a step. */
FUNCTION storageWords RETURNS CHARACTER (INPUT pcKind AS CHARACTER, INPUT pcTable AS CHARACTER,
                                         INPUT pcIndex AS CHARACTER, INPUT pcArea AS CHARACTER,
                                         INPUT plOnline AS LOGICAL):
    DEFINE VARIABLE cPrimary AS CHARACTER NO-UNDO.

    IF pcKind = "ACTIVATE" THEN DO:
        cPrimary = IF plOnline THEN primaryIndex(pcTable) ELSE "".
        IF NOT isObjectName(cPrimary) OR NOT shellSafe(cPrimary) THEN cPrimary = "".
        RETURN "idxactivate " + shellWord(pcTable + "." + pcIndex)
             + (IF cPrimary <> "" AND cPrimary <> pcIndex THEN " useindex " + shellWord(cPrimary) ELSE "").
    END.
    IF pcIndex <> "" THEN RETURN "idxmove " + shellWord(pcTable + "." + pcIndex) + " " + shellWord(pcArea).
    RETURN "tablemove " + shellWord(pcTable) + " " + shellWord(pcArea).
END FUNCTION.

/* The words that connect the database again after proutil: its name in quotes and the
   other parameters of the session. ? when they cannot be rebuilt: the session does not
   keep its password, and a name with a quote would end the quotes. */
FUNCTION reconnectWords RETURNS CHARACTER (INPUT pcName AS CHARACTER, INPUT pcParams AS CHARACTER):
    DEFINE VARIABLE cRest AS CHARACTER NO-UNDO.
    DEFINE VARIABLE i     AS INTEGER   NO-UNDO.

    IF pcName = ? OR pcParams = ? OR INDEX(pcName, CHR(34)) > 0 THEN RETURN ?.
    DO i = 1 TO NUM-ENTRIES(pcParams):
        IF TRIM(ENTRY(i, pcParams)) = "-P" OR TRIM(ENTRY(i, pcParams)) BEGINS "-P " THEN RETURN ?.
    END.
    cRest = REPLACE(pcParams, "-db " + pcName, "").
    IF cRest = pcParams THEN RETURN ?.
    RETURN "-db " + CHR(34) + pcName + CHR(34) + " " + REPLACE(TRIM(cRest, ","), ",", " ").
END FUNCTION.

/* Adds an area to the scratch database, so that a move has its target. */
PROCEDURE addArea:
    DEFINE INPUT PARAMETER pcArea AS CHARACTER NO-UNDO.

    DEFINE VARIABLE cFile AS CHARACTER NO-UNDO.

    cFile = tempFile(".df").
    OUTPUT STREAM sFile TO VALUE(cFile).
    PUT STREAM sFile UNFORMATTED 'AREA "' pcArea '"' SKIP.
    OUTPUT STREAM sFile CLOSE.
    RUN addAreas(cFile).
    OS-DELETE VALUE(cFile).
END PROCEDURE.

/* Builds an index or moves a table or index with proutil next to the
   database: online when the database is served, with the session
   disconnected when it holds the database alone. When proutil is not there,
   or the database is on another machine, the reply gives the line to run. */
PROCEDURE doStorage:
    DEFINE INPUT PARAMETER pcKind  AS CHARACTER NO-UNDO.
    DEFINE INPUT PARAMETER pcTable AS CHARACTER NO-UNDO.
    DEFINE INPUT PARAMETER pcIndex AS CHARACTER NO-UNDO.
    DEFINE INPUT PARAMETER pcArea  AS CHARACTER NO-UNDO.

    DEFINE VARIABLE cDb      AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cParams  AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cDlc     AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cTool    AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cWords   AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cOut     AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cText    AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cDir     AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cConnect AS CHARACTER NO-UNDO.
    DEFINE VARIABLE lSingle  AS LOGICAL   NO-UNDO.
    DEFINE VARIABLE lRemote  AS LOGICAL   NO-UNDO.

    IF glReadOnly THEN DO:
        RUN refuseWith("The connection is read-only.").
        RETURN.
    END.
    IF NUM-DBS < 1 THEN DO:
        RUN refuseWith("No database is connected.").
        RETURN.
    END.
    IF NOT isObjectName(pcTable) OR (pcIndex <> "" AND NOT isObjectName(pcIndex))
       OR (pcKind = "ACTIVATE" AND pcIndex = "")
       OR (pcKind = "MOVE" AND NOT isAreaName(pcArea))
       OR NOT shellSafe(pcTable + pcIndex + pcArea) THEN DO:
        RUN refuseWith("A name of the step cannot be used.").
        RETURN.
    END.
    ASSIGN cDb = REPLACE(PDBNAME(1), "~\", "/")
           cParams = DBPARAM(1)
           cDlc = REPLACE(OS-GETENV("DLC"), "~\", "/")
           lSingle = LOOKUP("-1", cParams) > 0
           lRemote = INDEX(cParams, "-H ") > 0 OR INDEX(cParams, "-S ") > 0
           cConnect = reconnectWords(PDBNAME(1), cParams)
           cWords = storageWords(pcKind, pcTable, pcIndex, pcArea, NOT lSingle).
    cTool = (IF cDlc = ? THEN "" ELSE cDlc) + "/bin/" + (IF OPSYS = "WIN32" THEN "proutil.bat" ELSE "proutil").
    FILE-INFO:FILE-NAME = cTool.
    IF lRemote OR cConnect = ? OR cDlc = ? OR FILE-INFO:FULL-PATHNAME = ?
       OR NOT shellSafe(cDb + cDlc + SESSION:TEMP-DIRECTORY) THEN DO:
        RUN sendLine("OK" + gcTab + "person" + gcTab + toWire("proutil " + shellWord(cDb) + " -C " + cWords)).
        RETURN.
    END.
    ASSIGN cOut = tempFile(".txt")
           cDir = RIGHT-TRIM(REPLACE(SESSION:TEMP-DIRECTORY, "~\", "/"), "/").
    IF pcKind = "MOVE" AND gcScratch <> "" THEN RUN addArea(pcArea).
    /* proutil waits for every session that the database had when it started,
       this one included, so this one leaves for the time of the step. */
    DISCONNECT VALUE(LDBNAME(1)) NO-ERROR.
    IF OPSYS = "WIN32" THEN
        OS-COMMAND SILENT VALUE('"cd /d ' + shellWord(cDir) + " && " + shellWord(cTool) + " "
                                + shellWord(cDb) + " -C " + cWords + " > " + shellWord(cOut)
                                + ' 2>&1"').
    ELSE
        OS-COMMAND SILENT VALUE("cd " + shellWord(cDir) + " && " + shellWord(cTool) + " "
                                + shellWord(cDb) + " -C " + cWords + " > " + shellWord(cOut)
                                + " 2>&1 < /dev/null").
    CONNECT VALUE(cConnect) NO-ERROR.
    cText = fileText(cOut, 0).
    OS-DELETE VALUE(cOut).
    IF NUM-DBS < 1 THEN DO:
        RUN refuseWith("The database did not open again after proutil: " + cText).
        RETURN.
    END.
    IF INDEX(cText, "has been activated") > 0 OR INDEX(cText, "has been moved") > 0
       OR INDEX(cText, "is already active") > 0 THEN RUN sendLine("OK").
    ELSE RUN refuseWith(IF cText = "" THEN "proutil " + cWords + " gave no answer." ELSE cText).
END PROCEDURE.
