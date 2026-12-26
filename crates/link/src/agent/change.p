DEFINE VARIABLE giErrorMax AS INTEGER NO-UNDO INITIAL 6000.

PROCEDURE doDump:
    DEFINE VARIABLE cFile AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cOld  AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cText AS CHARACTER NO-UNDO INITIAL "".

    IF NUM-DBS < 1 THEN DO:
        RUN refuseWith("No database is connected.").
        RETURN.
    END.
    cFile = tempFile(".df").
    cOld = LDBNAME("DICTDB").
    CREATE ALIAS DICTDB FOR DATABASE VALUE(LDBNAME(1)) NO-ERROR.
    RUN prodict/dump_df.p ("ALL", cFile, "UTF-8") NO-ERROR.
    IF ERROR-STATUS:ERROR THEN
        cText = IF ERROR-STATUS:NUM-MESSAGES > 0 THEN ERROR-STATUS:GET-MESSAGE(1)
                ELSE "The schema could not be dumped.".
    IF cOld = ? THEN DELETE ALIAS DICTDB.
    ELSE CREATE ALIAS DICTDB FOR DATABASE VALUE(cOld) NO-ERROR.
    IF cText = "" THEN DO:
        RUN sendFile(cFile, TRUE, 10000000).
        RUN sendLine("OK").
    END.
    ELSE RUN refuseWith(cText).
    OS-DELETE VALUE(cFile).
END PROCEDURE.

/* The text of a file from byte piFrom on, at most giErrorMax characters. */
FUNCTION fileText RETURNS CHARACTER (INPUT pcFile AS CHARACTER, INPUT piFrom AS INT64):
    DEFINE VARIABLE lcText AS LONGCHAR NO-UNDO.

    FILE-INFO:FILE-NAME = pcFile.
    IF FILE-INFO:FULL-PATHNAME = ? OR FILE-INFO:FILE-SIZE <= piFrom THEN RETURN "".
    COPY-LOB FROM FILE FILE-INFO:FULL-PATHNAME STARTING AT piFrom + 1
        FOR MIN(FILE-INFO:FILE-SIZE - piFrom, giErrorMax) TO lcText NO-ERROR.
    RETURN TRIM(REPLACE(STRING(lcText), CHR(13), "")).
END FUNCTION.

FUNCTION fileSize RETURNS INT64 (INPUT pcFile AS CHARACTER):
    FILE-INFO:FILE-NAME = pcFile.
    IF FILE-INFO:FULL-PATHNAME = ? THEN RETURN 0.
    RETURN FILE-INFO:FILE-SIZE.
END FUNCTION.

FUNCTION fileStamp RETURNS CHARACTER (INPUT pcFile AS CHARACTER):
    FILE-INFO:FILE-NAME = pcFile.
    IF FILE-INFO:FULL-PATHNAME = ? THEN RETURN "".
    RETURN STRING(FILE-INFO:FILE-SIZE) + "/" + STRING(FILE-INFO:FILE-MOD-DATE)
         + "/" + STRING(FILE-INFO:FILE-MOD-TIME).
END FUNCTION.

PROCEDURE doLoad:
    DEFINE VARIABLE cFile  AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cError AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cSeen  AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cNew   AS CHARACTER NO-UNDO.
    DEFINE VARIABLE iSize  AS INT64     NO-UNDO.
    DEFINE VARIABLE cOld   AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cText  AS CHARACTER NO-UNDO INITIAL "".
    DEFINE VARIABLE lOk    AS LOGICAL   NO-UNDO.

    cFile = tempFile(".df").
    RUN receiveText(cFile, TRUE, OUTPUT lOk).
    IF NOT lOk THEN DO:
        OS-DELETE VALUE(cFile).
        IF NOT glQuit THEN RUN sendLine("ERROR" + gcTab + "the text of the request is broken").
        glQuit = TRUE.
        RETURN.
    END.
    IF glReadOnly THEN DO:
        OS-DELETE VALUE(cFile).
        RUN refuseWith("The connection is read-only.").
        RETURN.
    END.
    IF gcScratch <> "" THEN RUN addAreas(cFile).
    IF NUM-DBS < 1 THEN DO:
        OS-DELETE VALUE(cFile).
        RUN refuseWith("No database is connected.").
        RETURN.
    END.
    cError = LDBNAME(1) + ".e".
    ASSIGN cSeen = fileStamp(cError) iSize = fileSize(cError).
    cOld = LDBNAME("DICTDB").
    CREATE ALIAS DICTDB FOR DATABASE VALUE(LDBNAME(1)) NO-ERROR.
    RUN prodict/load_df.p (cFile) NO-ERROR.
    IF ERROR-STATUS:ERROR AND ERROR-STATUS:NUM-MESSAGES > 0 THEN
        cText = ERROR-STATUS:GET-MESSAGE(1).
    IF cOld = ? THEN DELETE ALIAS DICTDB.
    ELSE CREATE ALIAS DICTDB FOR DATABASE VALUE(cOld) NO-ERROR.
    OS-DELETE VALUE(cFile).
    IF fileStamp(cError) <> cSeen AND fileStamp(cError) <> "" THEN DO:
        cNew = fileText(cError, iSize).
        IF INDEX(cNew, "unsuccessful") > 0 OR INDEX(cNew, "** Error") > 0 THEN cText = cNew.
    END.
    IF cSeen = "" THEN OS-DELETE VALUE(cError).
    IF cText <> "" THEN RUN refuseWith(cText).
    ELSE RUN sendLine("OK").
END PROCEDURE.

PROCEDURE runProgram:
    DEFINE VARIABLE cFile   AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cOutput AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cText   AS CHARACTER NO-UNDO INITIAL "".
    DEFINE VARIABLE lOk     AS LOGICAL   NO-UNDO.
    DEFINE VARIABLE lPassed AS LOGICAL   NO-UNDO INITIAL FALSE.
    DEFINE VARIABLE i       AS INTEGER   NO-UNDO.

    cFile = tempFile(".p").
    RUN receiveText(cFile, FALSE, OUTPUT lOk).
    IF NOT lOk THEN DO:
        OS-DELETE VALUE(cFile).
        IF NOT glQuit THEN RUN sendLine("ERROR" + gcTab + "the text of the request is broken").
        glQuit = TRUE.
        RETURN.
    END.
    IF glReadOnly THEN DO:
        OS-DELETE VALUE(cFile).
        RUN refuseWith("The connection is read-only.").
        RETURN.
    END.
    cOutput = tempFile(".txt").
    OUTPUT TO VALUE(cOutput).
    RUN sessionFormats.
    COMPILE VALUE(cFile) NO-ERROR.
    IF COMPILER:ERROR THEN DO:
        DO i = 1 TO MIN(COMPILER:NUM-MESSAGES, 50):
            PUT UNFORMATTED COMPILER:GET-MESSAGE(i) SKIP.
        END.
    END.
    ELSE DO ON ERROR UNDO, LEAVE ON STOP UNDO, LEAVE ON QUIT UNDO, LEAVE ON ENDKEY UNDO, LEAVE:
        RUN VALUE(cFile) NO-ERROR.
        IF ERROR-STATUS:ERROR OR ERROR-STATUS:NUM-MESSAGES > 0 THEN DO:
            DO i = 1 TO MIN(ERROR-STATUS:NUM-MESSAGES, 50):
                PUT UNFORMATTED ERROR-STATUS:GET-MESSAGE(i) SKIP.
            END.
            IF ERROR-STATUS:ERROR AND RETURN-VALUE <> ? AND RETURN-VALUE <> "" THEN
                PUT UNFORMATTED RETURN-VALUE SKIP.
        END.
        lPassed = NOT ERROR-STATUS:ERROR AND ERROR-STATUS:NUM-MESSAGES = 0.
    END.
    RUN agentFormats.
    OUTPUT CLOSE.
    OS-DELETE VALUE(cFile).
    RUN sendFile(cOutput, FALSE, giOutputMax).
    OS-DELETE VALUE(cOutput).
    RUN sendLine("OK" + gcTab + (IF lPassed THEN "yes" ELSE "no")).
END PROCEDURE.
