DEFINE VARIABLE giStaleSeconds AS INTEGER NO-UNDO INITIAL 600.

FUNCTION isScratchName RETURNS LOGICAL (INPUT pcName AS CHARACTER):
    IF NOT pcName BEGINS "oxs-scratch-" OR LENGTH(pcName) > 64 THEN RETURN FALSE.
    RETURN TRIM(pcName, "abcdefghijklmnopqrstuvwxyz0123456789-") = "".
END FUNCTION.

FUNCTION ageSeconds RETURNS INT64 (INPUT pcPath AS CHARACTER):
    FILE-INFO:FILE-NAME = pcPath.
    IF FILE-INFO:FULL-PATHNAME = ? THEN RETURN ?.
    RETURN (TODAY - FILE-INFO:FILE-MOD-DATE) * 86400 + TIME - FILE-INFO:FILE-MOD-TIME.
END FUNCTION.

/* Removes the scratch databases below pcRoot that no session holds. */
PROCEDURE sweepScratch:
    DEFINE INPUT PARAMETER pcRoot AS CHARACTER NO-UNDO.
    DEFINE INPUT PARAMETER pcKeep AS CHARACTER NO-UNDO.

    DEFINE VARIABLE cName AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cPath AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cType AS CHARACTER NO-UNDO.
    DEFINE VARIABLE n     AS INTEGER   NO-UNDO.

    FILE-INFO:FILE-NAME = pcRoot.
    IF FILE-INFO:FULL-PATHNAME = ? THEN RETURN.
    INPUT STREAM sFile FROM OS-DIR(pcRoot).
    REPEAT ON ENDKEY UNDO, LEAVE ON ERROR UNDO, LEAVE:
        IMPORT STREAM sFile cName cPath cType.
        n = n + 1.
        IF n > giListMax THEN LEAVE.
        IF INDEX(cType, "D") = 0 OR NOT isScratchName(cName) OR cName = pcKeep THEN NEXT.
        FILE-INFO:FILE-NAME = cPath + "/scratch.lk".
        IF FILE-INFO:FULL-PATHNAME <> ? THEN NEXT.
        IF ageSeconds(cPath) < giStaleSeconds THEN NEXT.
        OS-DELETE VALUE(cPath) RECURSIVE.
    END.
    INPUT STREAM sFile CLOSE.
END PROCEDURE.

FUNCTION shellWord RETURNS CHARACTER (INPUT pcWord AS CHARACTER):
    IF OPSYS = "WIN32" THEN RETURN '"' + pcWord + '"'.
    RETURN "'" + pcWord + "'".
END FUNCTION.

PROCEDURE doScratch:
    DEFINE INPUT PARAMETER pcRoot AS CHARACTER NO-UNDO.
    DEFINE INPUT PARAMETER pcName AS CHARACTER NO-UNDO.

    DEFINE VARIABLE cDlc AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cDir AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cDb  AS CHARACTER NO-UNDO.

    IF NUM-DBS > 0 OR gcScratch <> "" THEN DO:
        RUN refuseWith("A scratch database needs a session with no database.").
        RETURN.
    END.
    IF pcRoot = "" THEN pcRoot = SESSION:TEMP-DIRECTORY.
    pcRoot = RIGHT-TRIM(REPLACE(pcRoot, "~\", "/"), "/").
    cDlc = REPLACE(OS-GETENV("DLC"), "~\", "/").
    IF NOT isScratchName(pcName) OR INDEX(pcRoot, "'") > 0 OR INDEX(pcRoot, '"') > 0
       OR cDlc = ? OR INDEX(cDlc, "'") > 0 OR INDEX(cDlc, '"') > 0 THEN DO:
        RUN refuseWith("The scratch folder or DLC cannot be used.").
        RETURN.
    END.
    RUN sweepScratch(pcRoot, pcName).
    ASSIGN cDir = pcRoot + "/" + pcName cDb = cDir + "/scratch".
    OS-CREATE-DIR VALUE(cDir).
    gcScratch = cDir.
    FILE-INFO:FILE-NAME = cDb + ".db".
    IF FILE-INFO:FULL-PATHNAME = ? THEN DO:
        IF OPSYS = "WIN32" THEN
            OS-COMMAND SILENT VALUE('"' + shellWord(cDlc + "/bin/prodb.bat") + " "
                                    + shellWord(cDb) + ' empty"').
        ELSE
            OS-COMMAND SILENT VALUE(shellWord(cDlc + "/bin/prodb") + " " + shellWord(cDb)
                                    + " empty >/dev/null 2>&1").
    END.
    CONNECT VALUE("-db " + QUOTER(cDb) + " -1 -ld scratch") NO-ERROR.
    IF NUM-DBS < 1 THEN DO:
        RUN refuseWith("The scratch database did not start: "
                   + (IF ERROR-STATUS:NUM-MESSAGES > 0 THEN ERROR-STATUS:GET-MESSAGE(1) ELSE "")).
        RETURN.
    END.
    RUN sendLine("OK").
END PROCEDURE.

PROCEDURE dropScratch:
    IF gcScratch = "" THEN RETURN.
    IF CONNECTED("scratch") THEN DISCONNECT "scratch" NO-ERROR.
    OS-DELETE VALUE(gcScratch) RECURSIVE.
    gcScratch = "".
END PROCEDURE.
