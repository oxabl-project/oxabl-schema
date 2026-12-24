FUNCTION cellText RETURNS CHARACTER (INPUT phFld AS HANDLE, INPUT piExt AS INTEGER):
    DEFINE VARIABLE cType AS CHARACTER NO-UNDO.
    DEFINE VARIABLE iSize AS INT64     NO-UNDO.
    DEFINE VARIABLE rRaw  AS RAW       NO-UNDO.
    DEFINE VARIABLE cText AS CHARACTER NO-UNDO.

    cType = phFld:DATA-TYPE.
    IF cType = "BLOB" OR cType = "CLOB" THEN DO:
        iSize = LENGTH(phFld:BUFFER-VALUE()) NO-ERROR.
        IF iSize = ? THEN RETURN ?.
        RETURN STRING(iSize) + (IF cType = "BLOB" THEN " bytes" ELSE " characters").
    END.
    IF phFld:BUFFER-VALUE(piExt) = ? THEN RETURN ?.
    CASE cType:
        WHEN "CHARACTER" THEN DO:
            cText = phFld:BUFFER-VALUE(piExt).
            RETURN SUBSTRING(cText, 1, giTextMax).
        END.
        WHEN "DECIMAL" THEN RETURN decimalText(phFld:BUFFER-VALUE(piExt)).
        WHEN "DATE" OR WHEN "DATETIME" OR WHEN "DATETIME-TZ" THEN
            RETURN ISO-DATE(phFld:BUFFER-VALUE(piExt)).
        WHEN "LOGICAL" THEN RETURN (IF phFld:BUFFER-VALUE(piExt) THEN "yes" ELSE "no").
        WHEN "RAW" THEN DO:
            rRaw = phFld:BUFFER-VALUE(piExt).
            IF LENGTH(rRaw) > giRawMax THEN rRaw = GET-BYTES(rRaw, 1, giRawMax).
            RETURN LOWER(STRING(HEX-ENCODE(rRaw))).
        END.
    END CASE.
    RETURN STRING(phFld:BUFFER-VALUE(piExt)).
END FUNCTION.

/* Whether the index pcName of phBuf is active. Both names come from the
   buffer, not from a request. */
FUNCTION indexActive RETURNS LOGICAL (INPUT phBuf AS HANDLE, INPUT pcName AS CHARACTER):
    DEFINE VARIABLE hFile  AS HANDLE  NO-UNDO.
    DEFINE VARIABLE hIndex AS HANDLE  NO-UNDO.
    DEFINE VARIABLE lOk    AS LOGICAL NO-UNDO INITIAL TRUE.

    IF NOT isName(pcName) OR NOT isName(phBuf:TABLE) THEN RETURN FALSE.
    hFile = dbBuffer("_File").
    hIndex = dbBuffer("_Index").
    IF hFile = ? OR hIndex = ? THEN RETURN TRUE.
    hFile:FIND-FIRST("WHERE _File-Name = " + QUOTER(phBuf:TABLE), NO-LOCK) NO-ERROR.
    IF hFile:AVAILABLE THEN
        hIndex:FIND-FIRST("WHERE _File-recid = " + STRING(hFile:RECID)
                          + " AND _Index-Name = " + QUOTER(pcName), NO-LOCK) NO-ERROR.
    IF hIndex:AVAILABLE THEN lOk = hIndex:BUFFER-FIELD("_Active"):BUFFER-VALUE.
    DELETE OBJECT hFile.
    DELETE OBJECT hIndex.
    RETURN lOk.
END FUNCTION.

/* The index of phBuf named pcName, as the buffer names it, or ? when there is
   none, or it is a word index or inactive. */
FUNCTION orderIndex RETURNS CHARACTER (INPUT phBuf AS HANDLE, INPUT pcName AS CHARACTER):
    DEFINE VARIABLE cInfo AS CHARACTER NO-UNDO.
    DEFINE VARIABLE i     AS INTEGER   NO-UNDO.

    DO i = 1 TO 1000:
        cInfo = phBuf:INDEX-INFORMATION(i).
        IF cInfo = ? THEN RETURN ?.
        IF ENTRY(1, cInfo) = pcName THEN DO:
            IF ENTRY(4, cInfo) = "1" OR NOT indexActive(phBuf, ENTRY(1, cInfo)) THEN RETURN ?.
            RETURN ENTRY(1, cInfo).
        END.
    END.
    RETURN ?.
END FUNCTION.

/* A user table of the first database, or ? when there is none. */
FUNCTION userTable RETURNS HANDLE (INPUT pcName AS CHARACTER):
    DEFINE VARIABLE hBuf AS HANDLE NO-UNDO.

    IF NOT isName(pcName) THEN RETURN ?.
    hBuf = dbBuffer(pcName).
    IF hBuf = ? THEN RETURN ?.
    IF hBuf:TABLE-NUMBER < 1 OR hBuf:TABLE-NUMBER > giTablesMax THEN DO:
        DELETE OBJECT hBuf.
        RETURN ?.
    END.
    RETURN hBuf.
END FUNCTION.

PROCEDURE addColumns:
    DEFINE INPUT  PARAMETER phFld AS HANDLE  NO-UNDO.
    DEFINE INPUT-OUTPUT PARAMETER piPos AS INTEGER NO-UNDO.

    DEFINE VARIABLE i AS INTEGER NO-UNDO.

    IF phFld:EXTENT = 0 THEN DO:
        piPos = piPos + 1.
        CREATE ttCol.
        ASSIGN ttCol.iPos = piPos ttCol.hFld = phFld ttCol.iExt = 0.
        RUN sendLine("FIELD" + gcTab + toWire(phFld:NAME)).
        RETURN.
    END.
    DO i = 1 TO phFld:EXTENT:
        piPos = piPos + 1.
        CREATE ttCol.
        ASSIGN ttCol.iPos = piPos ttCol.hFld = phFld ttCol.iExt = i.
        RUN sendLine("FIELD" + gcTab + toWire(phFld:NAME + "[" + STRING(i) + "]")).
    END.
END PROCEDURE.

PROCEDURE addFields:
    DEFINE INPUT  PARAMETER phBuf    AS HANDLE    NO-UNDO.
    DEFINE INPUT  PARAMETER pcFields AS CHARACTER NO-UNDO.
    DEFINE OUTPUT PARAMETER pcBad    AS CHARACTER NO-UNDO INITIAL "".

    DEFINE VARIABLE hFld AS HANDLE  NO-UNDO.
    DEFINE VARIABLE i    AS INTEGER NO-UNDO.
    DEFINE VARIABLE iPos AS INTEGER NO-UNDO.

    EMPTY TEMP-TABLE ttCol.
    IF pcFields = "" THEN DO:
        DO i = 1 TO phBuf:NUM-FIELDS:
            RUN addColumns(phBuf:BUFFER-FIELD(i), INPUT-OUTPUT iPos).
        END.
        RETURN.
    END.
    DO i = 1 TO NUM-ENTRIES(pcFields):
        hFld = ?.
        IF isName(ENTRY(i, pcFields)) THEN
            hFld = phBuf:BUFFER-FIELD(ENTRY(i, pcFields)) NO-ERROR.
        IF NOT VALID-HANDLE(hFld) THEN DO:
            pcBad = ENTRY(i, pcFields).
            RETURN.
        END.
    END.
    DO i = 1 TO NUM-ENTRIES(pcFields):
        RUN addColumns(phBuf:BUFFER-FIELD(ENTRY(i, pcFields)), INPUT-OUTPUT iPos).
    END.
END PROCEDURE.

PROCEDURE sendRows:
    DEFINE INPUT PARAMETER phBuf AS HANDLE NO-UNDO.

    FOR EACH ttRow BY ttRow.iSeq:
        phBuf:FIND-BY-ROWID(ttRow.rRow, NO-LOCK) NO-ERROR.
        IF NOT phBuf:AVAILABLE THEN NEXT.
        RUN sendLine("ROW" + gcTab + STRING(ttRow.rRow)).
        FOR EACH ttCol BY ttCol.iPos:
            RUN sendLine("V" + gcTab + toValue(cellText(ttCol.hFld, ttCol.iExt))).
        END.
    END.
END PROCEDURE.

/* Reads up to piLimit rows from where the query stands, forward or back. */
PROCEDURE collectRows:
    DEFINE INPUT  PARAMETER phQuery  AS HANDLE  NO-UNDO.
    DEFINE INPUT  PARAMETER plBack   AS LOGICAL NO-UNDO.
    DEFINE INPUT  PARAMETER plFirst  AS LOGICAL NO-UNDO.
    DEFINE INPUT  PARAMETER piLimit  AS INTEGER NO-UNDO.
    DEFINE OUTPUT PARAMETER plMore   AS LOGICAL NO-UNDO.

    DEFINE VARIABLE hBuf AS HANDLE  NO-UNDO.
    DEFINE VARIABLE n    AS INTEGER NO-UNDO.

    hBuf = phQuery:GET-BUFFER-HANDLE(1).
    EMPTY TEMP-TABLE ttRow.
    DO WHILE TRUE:
        IF plFirst THEN DO:
            IF plBack THEN phQuery:GET-LAST(NO-LOCK) NO-ERROR.
            ELSE phQuery:GET-FIRST(NO-LOCK) NO-ERROR.
            plFirst = FALSE.
        END.
        ELSE IF plBack THEN phQuery:GET-PREV(NO-LOCK) NO-ERROR.
        ELSE phQuery:GET-NEXT(NO-LOCK) NO-ERROR.
        IF NOT hBuf:AVAILABLE THEN LEAVE.
        IF n = piLimit THEN DO:
            plMore = TRUE.
            LEAVE.
        END.
        n = n + 1.
        CREATE ttRow.
        ASSIGN ttRow.iSeq = (IF plBack THEN piLimit - n ELSE n) ttRow.rRow = hBuf:ROWID.
    END.
END PROCEDURE.

FUNCTION rowidText RETURNS CHARACTER (INPUT plLast AS LOGICAL):
    IF plLast THEN FIND LAST ttRow NO-ERROR.
    ELSE FIND FIRST ttRow NO-ERROR.
    IF NOT AVAILABLE ttRow THEN RETURN "".
    RETURN STRING(ttRow.rRow).
END FUNCTION.

FUNCTION isCursor RETURNS LOGICAL (INPUT pcCursor AS CHARACTER):
    IF LENGTH(pcCursor) < 3 OR LENGTH(pcCursor) > 40 THEN RETURN FALSE.
    IF NOT pcCursor BEGINS "0x" THEN RETURN FALSE.
    RETURN TRIM(SUBSTRING(pcCursor, 3), "0123456789abcdefABCDEF") = "".
END FUNCTION.

/* Places the query at the cursor row. For a forward page the row itself is
   read, so the next GET-NEXT gives the row after it. */
FUNCTION placeAt RETURNS LOGICAL (INPUT phQuery AS HANDLE, INPUT pcCursor AS CHARACTER,
                                  INPUT plBack AS LOGICAL):
    DEFINE VARIABLE rRow AS ROWID NO-UNDO.

    rRow = TO-ROWID(pcCursor) NO-ERROR.
    IF rRow = ? THEN RETURN FALSE.
    phQuery:REPOSITION-TO-ROWID(rRow) NO-ERROR.
    IF ERROR-STATUS:ERROR THEN RETURN FALSE.
    IF plBack THEN RETURN TRUE.
    phQuery:GET-NEXT(NO-LOCK) NO-ERROR.
    RETURN phQuery:GET-BUFFER-HANDLE(1):AVAILABLE
       AND phQuery:GET-BUFFER-HANDLE(1):ROWID = rRow.
END FUNCTION.

PROCEDURE doRows:
    DEFINE INPUT PARAMETER pcLine AS CHARACTER NO-UNDO.

    DEFINE VARIABLE hBuf    AS HANDLE    NO-UNDO.
    DEFINE VARIABLE hQuery  AS HANDLE    NO-UNDO.
    DEFINE VARIABLE cIndex  AS CHARACTER NO-UNDO INITIAL "".
    DEFINE VARIABLE cBad    AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cCursor AS CHARACTER NO-UNDO.
    DEFINE VARIABLE lBack   AS LOGICAL   NO-UNDO.
    DEFINE VARIABLE lMore   AS LOGICAL   NO-UNDO.
    DEFINE VARIABLE iLimit  AS INTEGER   NO-UNDO.

    CREATE WIDGET-POOL.
    hBuf = userTable(fromText(wireField(pcLine, 3))).
    IF hBuf = ? THEN DO:
        RUN refuseWith("There is no table " + fromText(wireField(pcLine, 3)) + ".").
        RETURN.
    END.
    IF wireField(pcLine, 4) <> "" THEN DO:
        cIndex = orderIndex(hBuf, fromText(wireField(pcLine, 4))).
        IF cIndex = ? THEN DO:
            RUN refuseWith("There is no active index " + fromText(wireField(pcLine, 4))
                           + " to order the rows.").
            RETURN.
        END.
    END.
    ASSIGN cCursor = wireField(pcLine, 6) lBack = wireField(pcLine, 7) = "previous".
    iLimit = INTEGER(wireField(pcLine, 8)) NO-ERROR.
    IF iLimit = ? OR iLimit < 1 THEN iLimit = 1.
    IF iLimit > giRowsMax THEN iLimit = giRowsMax.
    IF cCursor <> "" AND NOT isCursor(cCursor) THEN DO:
        RUN refuseWith("The page position is not valid.").
        RETURN.
    END.
    RUN addFields(hBuf, fromText(wireField(pcLine, 5)), OUTPUT cBad).
    IF cBad <> "" THEN DO:
        RUN refuseWith("There is no field " + cBad + ".").
        RETURN.
    END.
    CREATE QUERY hQuery.
    hQuery:SET-BUFFERS(hBuf).
    hQuery:QUERY-PREPARE("FOR EACH " + hBuf:NAME + " NO-LOCK"
                         + (IF cIndex = "" THEN "" ELSE " USE-INDEX " + cIndex)
                         + " INDEXED-REPOSITION").
    hQuery:QUERY-OPEN().
    IF cCursor <> "" AND NOT placeAt(hQuery, cCursor, lBack) THEN DO:
        RUN refuseWith("That row is gone. Go back to the first page.").
        RETURN.
    END.
    RUN collectRows(hQuery, lBack, cCursor = "", iLimit, OUTPUT lMore).
    RUN sendRows(hBuf).
    IF lBack THEN
        RUN sendLine("OK" + gcTab + (IF cCursor <> "" THEN rowidText(TRUE) ELSE "")
                 + gcTab + (IF lMore THEN rowidText(FALSE) ELSE "")).
    ELSE
        RUN sendLine("OK" + gcTab + (IF lMore THEN rowidText(TRUE) ELSE "")
                 + gcTab + (IF cCursor <> "" THEN rowidText(FALSE) ELSE "")).
END PROCEDURE.
