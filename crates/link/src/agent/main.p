PROCEDURE dispatch:
    DEFINE INPUT PARAMETER pcLine AS CHARACTER NO-UNDO.

    DEFINE VARIABLE cKind AS CHARACTER NO-UNDO.

    IF NOT pcLine BEGINS "OXS1" + gcTab THEN DO:
        RUN sendLine("ERROR" + gcTab + "not a request").
        glQuit = TRUE.
        RETURN.
    END.
    cKind = wireField(pcLine, 2).
    CASE cKind:
        WHEN "HELLO" THEN DO:
            glReadOnly = wireField(pcLine, 4) <> "develop".
            gcToken = wireField(pcLine, 3).
            IF LENGTH(gcToken) < 8 OR LENGTH(gcToken) > 32
               OR TRIM(gcToken, "0123456789abcdef") <> "" THEN gcToken = "none".
            RUN sendLine("HELLO" + gcTab + "1" + gcTab + wireField(pcLine, 3)).
        END.
        WHEN "FACTS" THEN RUN doFacts.
        WHEN "ROWS" THEN RUN doRows(pcLine).
        WHEN "SEARCH" THEN RUN doSearch(pcLine).
        WHEN "MEASURE" THEN RUN doMeasure.
        WHEN "DUMP" THEN RUN doDump.
        WHEN "LOAD" THEN RUN doLoad.
        WHEN "RUN" THEN RUN runProgram.
        WHEN "ACTIVATE" THEN RUN doStorage("ACTIVATE", fromText(wireField(pcLine, 3)),
                                           fromText(wireField(pcLine, 4)), "").
        WHEN "MOVE" THEN RUN doStorage("MOVE", fromText(wireField(pcLine, 3)),
                                       fromText(wireField(pcLine, 4)), fromText(wireField(pcLine, 5))).
        WHEN "SCRATCH" THEN RUN doScratch(fromText(wireField(pcLine, 3)), wireField(pcLine, 4)).
        WHEN "QUIT" THEN DO:
            IF wireField(pcLine, 3) = "keep" AND gcScratch <> "" THEN DO:
                IF CONNECTED("scratch") THEN DISCONNECT "scratch" NO-ERROR.
                gcScratch = "".
            END.
            RUN sendLine("BYE").
            glQuit = TRUE.
        END.
        OTHERWISE DO:
            RUN sendLine("ERROR" + gcTab + toWire("unknown request " + cKind)).
            glQuit = TRUE.
        END.
    END CASE.
END PROCEDURE.

DEFINE VARIABLE cLine AS CHARACTER NO-UNDO.
DEFINE VARIABLE lEnd  AS LOGICAL   NO-UNDO.
DEFINE VARIABLE lDone AS LOGICAL   NO-UNDO.
DEFINE VARIABLE iSafe AS INTEGER   NO-UNDO.

DO iSafe = 32 TO 126:
    IF iSafe <> 37 THEN gcSafe = gcSafe + CHR(iSafe).
END.
gcTab = CHR(9).
ASSIGN gcNumSep = SESSION:NUMERIC-SEPARATOR gcNumPoint = SESSION:NUMERIC-DECIMAL-POINT
       gcDateFormat = SESSION:DATE-FORMAT.
RUN agentFormats.
IF OPSYS <> "WIN32" THEN INPUT STREAM sIn FROM VALUE("/dev/stdin").
RUN sendLine("READY").

mainLoop:
REPEAT ON ERROR UNDO, LEAVE ON STOP UNDO, LEAVE:
    RUN readLine(OUTPUT cLine, OUTPUT lEnd).
    IF lEnd THEN LEAVE mainLoop.
    lDone = FALSE.
    DO ON ERROR UNDO, LEAVE ON STOP UNDO, LEAVE ON QUIT UNDO, LEAVE ON ENDKEY UNDO, LEAVE:
        RUN dispatch(cLine) NO-ERROR.
        lDone = NOT ERROR-STATUS:ERROR.
    END.
    IF NOT lDone THEN
        RUN refuseWith("The request stopped: " + (IF ERROR-STATUS:NUM-MESSAGES > 0
                       THEN ERROR-STATUS:GET-MESSAGE(1) ELSE "an error")).
    IF glQuit THEN LEAVE mainLoop.
END.
RUN dropScratch.
QUIT.
