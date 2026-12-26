DEFINE VARIABLE giHits    AS INTEGER NO-UNDO.
DEFINE VARIABLE giRecords AS INTEGER NO-UNDO.
DEFINE VARIABLE glPartial AS LOGICAL NO-UNDO.

DEFINE TEMP-TABLE ttSearch NO-UNDO
    FIELD iSeq  AS INTEGER
    FIELD cName AS CHARACTER
    INDEX ixSeq IS UNIQUE PRIMARY iSeq.

/* The words of the text, joined by " & ": letters, digits and characters
   outside ASCII only, so the text cannot change the query. */
FUNCTION searchWords RETURNS CHARACTER (INPUT pcText AS CHARACTER):
    DEFINE VARIABLE cWords AS CHARACTER NO-UNDO INITIAL "".
    DEFINE VARIABLE cWord  AS CHARACTER NO-UNDO INITIAL "".
    DEFINE VARIABLE cChar  AS CHARACTER NO-UNDO.
    DEFINE VARIABLE i      AS INTEGER   NO-UNDO.

    DO i = 1 TO MIN(LENGTH(pcText), 200) + 1:
        cChar = IF i > LENGTH(pcText) THEN " " ELSE SUBSTRING(pcText, i, 1).
        IF ASC(cChar) > 127
           OR INDEX("abcdefghijklmnopqrstuvwxyz0123456789", LOWER(cChar)) > 0 THEN
            cWord = cWord + cChar.
        ELSE IF cWord <> "" THEN DO:
            cWords = cWords + (IF cWords = "" THEN "" ELSE " & ") + cWord.
            cWord = "".
        END.
    END.
    RETURN cWords.
END FUNCTION.

FUNCTION snippet RETURNS CHARACTER (INPUT pcValue AS CHARACTER, INPUT pcText AS CHARACTER):
    DEFINE VARIABLE iAt AS INTEGER NO-UNDO.

    iAt = INDEX(pcValue, pcText).
    IF iAt <= giHitMax / 2 THEN RETURN SUBSTRING(pcValue, 1, giHitMax).
    RETURN SUBSTRING(pcValue, iAt - INTEGER(giHitMax / 4), giHitMax).
END FUNCTION.

/* The element of an array field that holds the word, or 1, or 0 for a field with no extent. */
FUNCTION hitElement RETURNS INTEGER (INPUT phFld AS HANDLE, INPUT pcWord AS CHARACTER):
    DEFINE VARIABLE cValue AS CHARACTER NO-UNDO.
    DEFINE VARIABLE i      AS INTEGER   NO-UNDO.

    IF phFld:EXTENT = 0 THEN RETURN 0.
    DO i = 1 TO phFld:EXTENT:
        cValue = phFld:BUFFER-VALUE(i).
        IF cValue <> ? AND INDEX(CAPS(cValue), CAPS(pcWord)) > 0 THEN RETURN i.
    END.
    RETURN 1.
END FUNCTION.

PROCEDURE putHit:
    DEFINE INPUT PARAMETER phBuf   AS HANDLE    NO-UNDO.
    DEFINE INPUT PARAMETER pcField AS CHARACTER NO-UNDO.
    DEFINE INPUT PARAMETER pcValue AS CHARACTER NO-UNDO.
    DEFINE INPUT PARAMETER pcText  AS CHARACTER NO-UNDO.

    giHits = giHits + 1.
    RUN sendLine("HIT" + gcTab + toWire(phBuf:NAME) + gcTab + toWire(pcField) + gcTab
             + STRING(phBuf:ROWID) + gcTab + toWire(snippet(pcValue, pcText))).
END PROCEDURE.

FUNCTION overLimit RETURNS LOGICAL (INPUT piLimit AS INTEGER, INPUT piRecords AS INTEGER,
                                    INPUT piUntil AS INT64):
    IF giHits >= piLimit OR giRecords >= piRecords OR ETIME >= piUntil THEN DO:
        glPartial = TRUE.
        RETURN TRUE.
    END.
    RETURN FALSE.
END FUNCTION.

/* Searches the word indexes of phBuf; false when it has none. */
FUNCTION searchIndexed RETURNS LOGICAL (INPUT phBuf AS HANDLE, INPUT pcWords AS CHARACTER,
                                        INPUT piLimit AS INTEGER, INPUT piRecords AS INTEGER,
                                        INPUT piUntil AS INT64):
    DEFINE VARIABLE hQuery AS HANDLE    NO-UNDO.
    DEFINE VARIABLE cInfo  AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cField AS CHARACTER NO-UNDO.
    DEFINE VARIABLE lAny   AS LOGICAL   NO-UNDO.
    DEFINE VARIABLE hFld   AS HANDLE    NO-UNDO.
    DEFINE VARIABLE iElement AS INTEGER NO-UNDO.
    DEFINE VARIABLE i      AS INTEGER   NO-UNDO.

    DO i = 1 TO 1000:
        cInfo = phBuf:INDEX-INFORMATION(i).
        IF cInfo = ? THEN LEAVE.
        IF ENTRY(4, cInfo) <> "1" OR NOT indexActive(phBuf, ENTRY(1, cInfo)) THEN NEXT.
        lAny = TRUE.
        cField = ENTRY(5, cInfo).
        hQuery = openQuery(phBuf, "WHERE " + phBuf:NAME + "." + cField + " CONTAINS "
                           + QUOTER(pcWords)).
        IF hQuery = ? THEN NEXT.
        DO WHILE NOT overLimit(piLimit, piRecords, piUntil) AND nextRecord(hQuery):
            giRecords = giRecords + 1.
            hFld = phBuf:BUFFER-FIELD(cField).
            iElement = hitElement(hFld, ENTRY(1, pcWords, " ")).
            RUN putHit(phBuf, cField + (IF iElement = 0 THEN "" ELSE "[" + STRING(iElement) + "]"),
                    STRING(hFld:BUFFER-VALUE(iElement)), ENTRY(1, pcWords, " ")).
        END.
        DELETE OBJECT hQuery.
    END.
    RETURN lAny.
END FUNCTION.

PROCEDURE searchScan:
    DEFINE INPUT PARAMETER phBuf     AS HANDLE    NO-UNDO.
    DEFINE INPUT PARAMETER pcText    AS CHARACTER NO-UNDO.
    DEFINE INPUT PARAMETER piLimit   AS INTEGER   NO-UNDO.
    DEFINE INPUT PARAMETER piRecords AS INTEGER   NO-UNDO.
    DEFINE INPUT PARAMETER piUntil   AS INT64     NO-UNDO.

    DEFINE VARIABLE hQuery AS HANDLE    NO-UNDO.
    DEFINE VARIABLE hFld   AS HANDLE    NO-UNDO.
    DEFINE VARIABLE cValue AS CHARACTER NO-UNDO.
    DEFINE VARIABLE i      AS INTEGER   NO-UNDO.
    DEFINE VARIABLE j      AS INTEGER   NO-UNDO.

    hQuery = openQuery(phBuf, "").
    IF hQuery = ? THEN RETURN.
    DO WHILE NOT overLimit(piLimit, piRecords, piUntil) AND nextRecord(hQuery):
        giRecords = giRecords + 1.
        DO i = 1 TO phBuf:NUM-FIELDS:
            hFld = phBuf:BUFFER-FIELD(i).
            IF hFld:DATA-TYPE <> "CHARACTER" THEN NEXT.
            DO j = (IF hFld:EXTENT = 0 THEN 0 ELSE 1) TO hFld:EXTENT:
                cValue = hFld:BUFFER-VALUE(j).
                IF cValue <> ? AND INDEX(cValue, pcText) > 0 AND giHits < piLimit THEN
                    RUN putHit(phBuf, hFld:NAME + (IF j = 0 THEN "" ELSE "[" + STRING(j) + "]"),
                            cValue, pcText).
            END.
        END.
    END.
    DELETE OBJECT hQuery.
END PROCEDURE.

PROCEDURE searchTables:
    DEFINE INPUT PARAMETER pcTables AS CHARACTER NO-UNDO.

    DEFINE VARIABLE hBuf   AS HANDLE  NO-UNDO.
    DEFINE VARIABLE hQuery AS HANDLE  NO-UNDO.
    DEFINE VARIABLE i      AS INTEGER NO-UNDO.

    EMPTY TEMP-TABLE ttSearch.
    IF pcTables <> "" THEN DO:
        DO i = 1 TO MIN(NUM-ENTRIES(pcTables), giTablesMax):
            CREATE ttSearch.
            ASSIGN ttSearch.iSeq = i ttSearch.cName = ENTRY(i, pcTables).
        END.
        RETURN.
    END.
    hBuf = dbBuffer("_File").
    hQuery = openQuery(hBuf, "WHERE _File-Number > 0 AND _File-Number <= "
                       + STRING(giTablesMax) + " AND NOT _Hidden BY _File-Name").
    IF hQuery = ? THEN RETURN.
    DO WHILE i < giTablesMax AND nextRecord(hQuery):
        i = i + 1.
        CREATE ttSearch.
        ASSIGN ttSearch.iSeq = i ttSearch.cName = hBuf:BUFFER-FIELD("_File-Name"):BUFFER-VALUE.
    END.
    DELETE OBJECT hQuery.
    DELETE OBJECT hBuf.
END PROCEDURE.

PROCEDURE doSearch:
    DEFINE INPUT PARAMETER pcLine AS CHARACTER NO-UNDO.

    DEFINE VARIABLE cText    AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cWords   AS CHARACTER NO-UNDO.
    DEFINE VARIABLE hBuf     AS HANDLE    NO-UNDO.
    DEFINE VARIABLE iLimit   AS INTEGER   NO-UNDO.
    DEFINE VARIABLE iRecords AS INTEGER   NO-UNDO.
    DEFINE VARIABLE iUntil   AS INT64     NO-UNDO.

    CREATE WIDGET-POOL.
    cText = TRIM(fromText(wireField(pcLine, 3))).
    cWords = searchWords(cText).
    IF cWords = "" THEN DO:
        RUN refuseWith("Type a word to search for.").
        RETURN.
    END.
    ASSIGN iLimit = INTEGER(wireField(pcLine, 5)) iRecords = INTEGER(wireField(pcLine, 6))
           iUntil = ETIME + INTEGER(wireField(pcLine, 7)) NO-ERROR.
    IF ERROR-STATUS:ERROR OR iLimit = ? OR iRecords = ? OR iUntil = ? THEN DO:
        RUN refuseWith("The search limits are not valid.").
        RETURN.
    END.
    ASSIGN giHits = 0 giRecords = 0 glPartial = FALSE.
    RUN searchTables(fromText(wireField(pcLine, 4))).
    FOR EACH ttSearch BY ttSearch.iSeq:
        IF overLimit(iLimit, iRecords, iUntil) THEN LEAVE.
        hBuf = userTable(ttSearch.cName).
        IF hBuf = ? THEN DO:
            RUN refuseWith("There is no table " + ttSearch.cName + ".").
            RETURN.
        END.
        IF searchIndexed(hBuf, cWords, iLimit, iRecords, iUntil) THEN
            RUN sendLine("INDEXED" + gcTab + toWire(hBuf:NAME)).
        ELSE DO:
            RUN searchScan(hBuf, cText, iLimit, iRecords, iUntil).
            RUN sendLine("SCANNED" + gcTab + toWire(hBuf:NAME)).
        END.
        DELETE OBJECT hBuf.
    END.
    RUN sendLine("OK" + gcTab + (IF glPartial THEN "yes" ELSE "no")).
END PROCEDURE.
