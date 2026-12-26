DEFINE TEMP-TABLE ttFilter NO-UNDO
    FIELD iSeq  AS INTEGER
    FIELD hFld  AS HANDLE
    FIELD iExt  AS INTEGER
    FIELD cOp   AS CHARACTER
    FIELD cText AS CHARACTER
    FIELD dNum  AS DECIMAL
    FIELD tDate AS DATE
    FIELD lBool AS LOGICAL
    FIELD lWhere AS LOGICAL
    INDEX ixSeq IS UNIQUE PRIMARY iSeq.

DEFINE VARIABLE giFiltersMax AS INTEGER NO-UNDO INITIAL 8.
DEFINE VARIABLE giFilterMax  AS INTEGER NO-UNDO INITIAL 200.

FUNCTION searchWords RETURNS CHARACTER (INPUT pcText AS CHARACTER) FORWARD.
FUNCTION filterHolds RETURNS LOGICAL () FORWARD.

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

/* Reads up to piLimit rows from where the query stands, forward or back. A
   scan keeps the rows that pass the filters, and stops at its limits with the
   row it read last in grRead. */
DEFINE VARIABLE grRead AS ROWID NO-UNDO.

PROCEDURE collectRows:
    DEFINE INPUT  PARAMETER phQuery  AS HANDLE  NO-UNDO.
    DEFINE INPUT  PARAMETER plBack   AS LOGICAL NO-UNDO.
    DEFINE INPUT  PARAMETER plFirst  AS LOGICAL NO-UNDO.
    DEFINE INPUT  PARAMETER piLimit  AS INTEGER NO-UNDO.
    DEFINE INPUT  PARAMETER plScan   AS LOGICAL NO-UNDO.
    DEFINE INPUT  PARAMETER piReads  AS INTEGER NO-UNDO.
    DEFINE INPUT  PARAMETER piUntil  AS INT64   NO-UNDO.
    DEFINE OUTPUT PARAMETER plMore   AS LOGICAL NO-UNDO.
    DEFINE OUTPUT PARAMETER plPartial AS LOGICAL NO-UNDO.

    DEFINE VARIABLE hBuf   AS HANDLE  NO-UNDO.
    DEFINE VARIABLE n      AS INTEGER NO-UNDO.
    DEFINE VARIABLE iReads AS INTEGER NO-UNDO.

    hBuf = phQuery:GET-BUFFER-HANDLE(1).
    EMPTY TEMP-TABLE ttRow.
    grRead = ?.
    DO WHILE TRUE:
        IF plScan AND (iReads >= piReads OR ETIME >= piUntil) THEN DO:
            ASSIGN plPartial = grRead <> ? plMore = grRead <> ?.
            LEAVE.
        END.
        IF plFirst THEN DO:
            IF plBack THEN phQuery:GET-LAST(NO-LOCK) NO-ERROR.
            ELSE phQuery:GET-FIRST(NO-LOCK) NO-ERROR.
            plFirst = FALSE.
        END.
        ELSE IF plBack THEN phQuery:GET-PREV(NO-LOCK) NO-ERROR.
        ELSE phQuery:GET-NEXT(NO-LOCK) NO-ERROR.
        IF NOT hBuf:AVAILABLE THEN LEAVE.
        IF plScan THEN DO:
            ASSIGN iReads = iReads + 1 grRead = hBuf:ROWID.
            IF NOT filterHolds() THEN NEXT.
        END.
        IF n = piLimit THEN DO:
            plMore = TRUE.
            LEAVE.
        END.
        n = n + 1.
        CREATE ttRow.
        ASSIGN ttRow.iSeq = (IF plBack THEN piLimit - n ELSE n) ttRow.rRow = hBuf:ROWID.
        IF plScan AND n = piLimit THEN DO:
            plMore = TRUE.
            LEAVE.
        END.
    END.
END PROCEDURE.

FUNCTION rowidText RETURNS CHARACTER (INPUT plLast AS LOGICAL, INPUT plPartial AS LOGICAL):
    IF plPartial AND grRead <> ? THEN RETURN STRING(grRead).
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

/* A text of the session as CHR() calls: the query holds no text of a request. */
FUNCTION charExpr RETURNS CHARACTER (INPUT pcValue AS CHARACTER):
    DEFINE VARIABLE cOut  AS CHARACTER NO-UNDO INITIAL "".
    DEFINE VARIABLE iCode AS INTEGER   NO-UNDO.
    DEFINE VARIABLE i     AS INTEGER   NO-UNDO.

    IF pcValue = "" THEN RETURN '""'.
    DO i = 1 TO LENGTH(pcValue):
        iCode = ASC(SUBSTRING(pcValue, i, 1)).
        IF iCode < 1 THEN RETURN ?.
        cOut = cOut + (IF i = 1 THEN "" ELSE " + ") + "CHR(" + STRING(iCode) + ")".
    END.
    RETURN "(" + cOut + ")".
END FUNCTION.

FUNCTION isoDate RETURNS DATE (INPUT pcText AS CHARACTER):
    DEFINE VARIABLE iYear  AS INTEGER NO-UNDO.
    DEFINE VARIABLE iMonth AS INTEGER NO-UNDO.
    DEFINE VARIABLE iDay   AS INTEGER NO-UNDO.
    DEFINE VARIABLE tDate  AS DATE    NO-UNDO.

    IF NUM-ENTRIES(pcText, "-") <> 3 OR TRIM(pcText, "0123456789-") <> "" THEN RETURN ?.
    ASSIGN iYear = INTEGER(ENTRY(1, pcText, "-")) iMonth = INTEGER(ENTRY(2, pcText, "-"))
           iDay = INTEGER(ENTRY(3, pcText, "-")) NO-ERROR.
    IF ERROR-STATUS:ERROR THEN RETURN ?.
    tDate = DATE(iMonth, iDay, iYear) NO-ERROR.
    IF ERROR-STATUS:ERROR THEN RETURN ?.
    RETURN tDate.
END FUNCTION.

/* Whether a field leads an active word index of phBuf. */
FUNCTION wordIndexed RETURNS LOGICAL (INPUT phBuf AS HANDLE, INPUT pcField AS CHARACTER):
    DEFINE VARIABLE cInfo AS CHARACTER NO-UNDO.
    DEFINE VARIABLE i     AS INTEGER   NO-UNDO.

    DO i = 1 TO 1000:
        cInfo = phBuf:INDEX-INFORMATION(i).
        IF cInfo = ? THEN RETURN FALSE.
        IF ENTRY(4, cInfo) = "1" AND ENTRY(5, cInfo) = pcField
           AND indexActive(phBuf, ENTRY(1, cInfo)) THEN RETURN TRUE.
    END.
    RETURN FALSE.
END FUNCTION.

/* Whether a field leads an active index of phBuf that is not a word index: the
   index pcIndex when there is one, else any. */
FUNCTION leadsIndex RETURNS LOGICAL (INPUT phBuf AS HANDLE, INPUT pcField AS CHARACTER,
                                     INPUT pcIndex AS CHARACTER):
    DEFINE VARIABLE cInfo AS CHARACTER NO-UNDO.
    DEFINE VARIABLE i     AS INTEGER   NO-UNDO.

    DO i = 1 TO 1000:
        cInfo = phBuf:INDEX-INFORMATION(i).
        IF cInfo = ? THEN RETURN FALSE.
        IF ENTRY(4, cInfo) = "1" THEN NEXT.
        IF pcIndex <> "" AND ENTRY(1, cInfo) <> pcIndex THEN NEXT.
        IF ENTRY(5, cInfo) = pcField AND indexActive(phBuf, ENTRY(1, cInfo)) THEN RETURN TRUE.
    END.
    RETURN FALSE.
END FUNCTION.

/* Puts the value of the current filter in the field of its type; "" or why not. */
FUNCTION typedValue RETURNS CHARACTER (INPUT pcName AS CHARACTER, INPUT pcText AS CHARACTER):
    DEFINE VARIABLE cType AS CHARACTER NO-UNDO.

    cType = ttFilter.hFld:DATA-TYPE.
    IF LOOKUP(ttFilter.cOp, "begins,contains") > 0 AND cType <> "CHARACTER" THEN
        RETURN pcName + " is not text. Use =, > or <.".
    CASE cType:
        WHEN "CHARACTER" THEN ttFilter.cText = pcText.
        WHEN "INTEGER" OR WHEN "INT64" THEN DO:
            IF TRIM(pcText, "-0123456789") <> "" OR pcText = "" THEN
                RETURN pcName + " holds whole numbers.".
            ttFilter.dNum = INT64(pcText) NO-ERROR.
            IF ERROR-STATUS:ERROR THEN RETURN pcName + " holds whole numbers.".
        END.
        WHEN "DECIMAL" THEN DO:
            IF TRIM(pcText, "-0123456789.") <> "" OR pcText = "" THEN
                RETURN pcName + " holds numbers, such as 1.50.".
            ttFilter.dNum = DECIMAL(pcText) NO-ERROR.
            IF ERROR-STATUS:ERROR THEN RETURN pcName + " holds numbers, such as 1.50.".
        END.
        WHEN "DATE" THEN DO:
            ttFilter.tDate = isoDate(pcText).
            IF ttFilter.tDate = ? THEN RETURN pcName + " holds dates, such as 2024-03-01.".
        END.
        WHEN "LOGICAL" THEN DO:
            IF ttFilter.cOp <> "eq" THEN RETURN pcName + " is yes or no. Use =.".
            IF LOOKUP(pcText, "yes,true") > 0 THEN ttFilter.lBool = TRUE.
            ELSE IF LOOKUP(pcText, "no,false") > 0 THEN ttFilter.lBool = FALSE.
            ELSE RETURN pcName + " is yes or no.".
        END.
        OTHERWISE RETURN pcName + " can only be filtered with is unknown.".
    END CASE.
    RETURN "".
END FUNCTION.

/* Reads one filter of the request; "" or why it does not hold. */
FUNCTION addFilter RETURNS CHARACTER (INPUT phBuf AS HANDLE, INPUT piSeq AS INTEGER,
                                      INPUT pcName AS CHARACTER, INPUT pcOp AS CHARACTER,
                                      INPUT pcValue AS CHARACTER):
    DEFINE VARIABLE cBase AS CHARACTER NO-UNDO.
    DEFINE VARIABLE iExt  AS INTEGER   NO-UNDO INITIAL 0.
    DEFINE VARIABLE hFld  AS HANDLE    NO-UNDO.
    DEFINE VARIABLE cText AS CHARACTER NO-UNDO.

    cBase = pcName.
    IF INDEX(pcName, "[") > 0 THEN DO:
        cBase = SUBSTRING(pcName, 1, INDEX(pcName, "[") - 1).
        iExt = INTEGER(RIGHT-TRIM(SUBSTRING(pcName, INDEX(pcName, "[") + 1), "]")) NO-ERROR.
        IF ERROR-STATUS:ERROR OR iExt = ? OR iExt < 1 THEN RETURN "There is no field " + pcName + ".".
    END.
    IF isName(cBase) THEN hFld = phBuf:BUFFER-FIELD(cBase) NO-ERROR.
    IF NOT VALID-HANDLE(hFld) THEN RETURN "There is no field " + pcName + ".".
    IF iExt > hFld:EXTENT THEN RETURN "There is no field " + pcName + ".".
    IF hFld:EXTENT > 0 AND iExt = 0 THEN
        RETURN "Pick one element of " + cBase + ", such as " + cBase + "[1].".
    IF LOOKUP(pcOp, "eq,begins,contains,gt,lt,unknown") = 0 THEN RETURN "The filter is not valid.".
    CREATE ttFilter.
    ASSIGN ttFilter.iSeq = piSeq ttFilter.hFld = hFld ttFilter.iExt = iExt ttFilter.cOp = pcOp.
    IF pcOp = "unknown" THEN RETURN "".
    IF NOT pcValue BEGINS "=" THEN RETURN "Give a value to compare " + pcName + " with.".
    cText = fromText(SUBSTRING(pcValue, 2)).
    IF LENGTH(cText) > giFilterMax THEN RETURN "The value for " + pcName + " is too long.".
    IF ttFilter.hFld:DATA-TYPE <> "CHARACTER" THEN cText = TRIM(cText).
    RETURN typedValue(pcName, cText).
END FUNCTION.

/* The value of the current filter as an expression of the query. */
FUNCTION filterLiteral RETURNS CHARACTER ():
    CASE ttFilter.hFld:DATA-TYPE:
        WHEN "CHARACTER" THEN RETURN charExpr(ttFilter.cText).
        WHEN "INTEGER" OR WHEN "INT64" THEN RETURN "(" + STRING(INT64(ttFilter.dNum)) + ")".
        WHEN "DECIMAL" THEN RETURN "(" + decimalText(ttFilter.dNum) + ")".
        WHEN "DATE" THEN RETURN "DATE(" + STRING(MONTH(ttFilter.tDate)) + ","
                              + STRING(DAY(ttFilter.tDate)) + "," + STRING(YEAR(ttFilter.tDate)) + ")".
        WHEN "LOGICAL" THEN RETURN (IF ttFilter.lBool THEN "TRUE" ELSE "FALSE").
    END CASE.
    RETURN ?.
END FUNCTION.

/* Marks the filters that an index brackets: the others are tested row by row,
   under the limits of a scan, because a bracket with a test left in it reads
   the whole bracket in one step that nothing can stop. */
PROCEDURE markWhere:
    DEFINE INPUT PARAMETER phBuf   AS HANDLE    NO-UNDO.
    DEFINE INPUT PARAMETER pcIndex AS CHARACTER NO-UNDO.

    FOR EACH ttFilter:
        ttFilter.lWhere = FALSE.
        IF ttFilter.iExt > 0 THEN NEXT.
        IF ttFilter.cOp = "contains" THEN
            ttFilter.lWhere = pcIndex = "" AND searchWords(ttFilter.cText) <> ""
                              AND wordIndexed(phBuf, ttFilter.hFld:NAME).
        ELSE
            ttFilter.lWhere = leadsIndex(phBuf, ttFilter.hFld:NAME, pcIndex).
    END.
END PROCEDURE.

/* The WHERE of the filters that an index brackets, built from names of the buffer and typed
   values only. */
FUNCTION filterWhere RETURNS CHARACTER (INPUT phBuf AS HANDLE):
    DEFINE VARIABLE cWhere  AS CHARACTER NO-UNDO INITIAL "".
    DEFINE VARIABLE cRef    AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cLit    AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cClause AS CHARACTER NO-UNDO.

    FOR EACH ttFilter WHERE ttFilter.lWhere BY ttFilter.iSeq:
        cRef = phBuf:NAME + "." + ttFilter.hFld:NAME
             + (IF ttFilter.iExt > 0 THEN "[" + STRING(ttFilter.iExt) + "]" ELSE "").
        cLit = IF ttFilter.cOp = "unknown" THEN "?" ELSE filterLiteral().
        IF cLit = ? THEN RETURN ?.
        CASE ttFilter.cOp:
            WHEN "unknown" OR WHEN "eq" THEN cClause = cRef + " = " + cLit.
            WHEN "gt" THEN cClause = cRef + " > " + cLit.
            WHEN "lt" THEN cClause = cRef + " < " + cLit.
            WHEN "begins" THEN cClause = cRef + " BEGINS " + cLit.
            WHEN "contains" THEN
                cClause = cRef + " CONTAINS " + charExpr(searchWords(ttFilter.cText)).
        END CASE.
        cWhere = cWhere + (IF cWhere = "" THEN " WHERE " ELSE " AND ") + cClause.
    END.
    RETURN cWhere.
END FUNCTION.

/* Whether the record in phBuf passes every filter that the WHERE of the query
   leaves out, for a scan. */
FUNCTION filterHolds RETURNS LOGICAL ():
    DEFINE VARIABLE cValue  AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cHow    AS CHARACTER NO-UNDO.
    DEFINE VARIABLE dValue  AS DECIMAL   NO-UNDO.
    DEFINE VARIABLE tValue  AS DATE      NO-UNDO.
    DEFINE VARIABLE lPass   AS LOGICAL   NO-UNDO.

    FOR EACH ttFilter WHERE NOT ttFilter.lWhere BY ttFilter.iSeq:
        IF ttFilter.cOp = "unknown" THEN DO:
            IF ttFilter.hFld:BUFFER-VALUE(ttFilter.iExt) <> ? THEN RETURN FALSE.
            NEXT.
        END.
        IF ttFilter.hFld:BUFFER-VALUE(ttFilter.iExt) = ? THEN RETURN FALSE.
        CASE ttFilter.hFld:DATA-TYPE:
            WHEN "CHARACTER" THEN DO:
                cValue = ttFilter.hFld:BUFFER-VALUE(ttFilter.iExt).
                cHow = IF ttFilter.hFld:CASE-SENSITIVE THEN "CASE-SENSITIVE" ELSE "CAPS".
                CASE ttFilter.cOp:
                    WHEN "eq" THEN lPass = COMPARE(cValue, "=", ttFilter.cText, cHow).
                    WHEN "gt" THEN lPass = COMPARE(cValue, ">", ttFilter.cText, cHow).
                    WHEN "lt" THEN lPass = COMPARE(cValue, "<", ttFilter.cText, cHow).
                    WHEN "begins" THEN lPass = COMPARE(cValue, "BEGINS", ttFilter.cText, cHow).
                    WHEN "contains" THEN lPass = IF ttFilter.hFld:CASE-SENSITIVE
                        THEN INDEX(cValue, ttFilter.cText) > 0
                        ELSE INDEX(CAPS(cValue), CAPS(ttFilter.cText)) > 0.
                END CASE.
            END.
            WHEN "INTEGER" OR WHEN "INT64" OR WHEN "DECIMAL" THEN DO:
                dValue = DECIMAL(ttFilter.hFld:BUFFER-VALUE(ttFilter.iExt)).
                lPass = (ttFilter.cOp = "eq" AND dValue = ttFilter.dNum)
                     OR (ttFilter.cOp = "gt" AND dValue > ttFilter.dNum)
                     OR (ttFilter.cOp = "lt" AND dValue < ttFilter.dNum).
            END.
            WHEN "DATE" THEN DO:
                tValue = ttFilter.hFld:BUFFER-VALUE(ttFilter.iExt).
                lPass = (ttFilter.cOp = "eq" AND tValue = ttFilter.tDate)
                     OR (ttFilter.cOp = "gt" AND tValue > ttFilter.tDate)
                     OR (ttFilter.cOp = "lt" AND tValue < ttFilter.tDate).
            END.
            WHEN "LOGICAL" THEN lPass = ttFilter.hFld:BUFFER-VALUE(ttFilter.iExt) = ttFilter.lBool.
            OTHERWISE lPass = FALSE.
        END CASE.
        IF NOT lPass THEN RETURN FALSE.
    END.
    RETURN TRUE.
END FUNCTION.

/* Reads the filters from word 12 of the line on; "" or why they do not hold. */
FUNCTION readFilters RETURNS CHARACTER (INPUT phBuf AS HANDLE, INPUT pcLine AS CHARACTER):
    DEFINE VARIABLE cWhy AS CHARACTER NO-UNDO.
    DEFINE VARIABLE i    AS INTEGER   NO-UNDO.

    EMPTY TEMP-TABLE ttFilter.
    DO i = 1 TO giFiltersMax:
        IF wireField(pcLine, 9 + i * 3) = "" THEN LEAVE.
        cWhy = addFilter(phBuf, i, fromText(wireField(pcLine, 9 + i * 3)),
                         wireField(pcLine, 10 + i * 3), wireField(pcLine, 11 + i * 3)).
        IF cWhy <> "" THEN RETURN cWhy.
    END.
    RETURN "".
END FUNCTION.

/* The query of a page: the filters that an index brackets in its WHERE, and the
   rows read one by one (plScan) for the others. */
FUNCTION pageQuery RETURNS HANDLE (INPUT phBuf AS HANDLE, INPUT pcIndex AS CHARACTER,
                                   OUTPUT plScan AS LOGICAL, OUTPUT pcWhy AS CHARACTER):
    DEFINE VARIABLE hQuery AS HANDLE    NO-UNDO.
    DEFINE VARIABLE cWhere AS CHARACTER NO-UNDO INITIAL "".
    DEFINE VARIABLE cOrder AS CHARACTER NO-UNDO.

    cOrder = (IF pcIndex = "" THEN "" ELSE " USE-INDEX " + pcIndex) + " INDEXED-REPOSITION".
    IF CAN-FIND(FIRST ttFilter) THEN DO:
        RUN markWhere(phBuf, pcIndex).
        plScan = CAN-FIND(FIRST ttFilter WHERE NOT ttFilter.lWhere).
        cWhere = filterWhere(phBuf).
        IF cWhere = ? THEN DO:
            pcWhy = "A value of the filter cannot be read.".
            RETURN ?.
        END.
    END.
    CREATE QUERY hQuery.
    hQuery:SET-BUFFERS(phBuf).
    hQuery:QUERY-PREPARE("FOR EACH " + phBuf:NAME + " NO-LOCK" + cWhere + cOrder) NO-ERROR.
    IF ERROR-STATUS:ERROR THEN DO:
        pcWhy = "These filters cannot be read in this order. Order by the primary index.".
        RETURN ?.
    END.
    IF cWhere <> "" AND ENTRY(1, hQuery:INDEX-INFORMATION(1)) = "WHOLE-INDEX" THEN DO:
        plScan = TRUE.
        FOR EACH ttFilter:
            ttFilter.lWhere = FALSE.
        END.
        hQuery:QUERY-PREPARE("FOR EACH " + phBuf:NAME + " NO-LOCK" + cOrder).
    END.
    hQuery:QUERY-OPEN().
    RETURN hQuery.
END FUNCTION.

/* Places the query so that the next GET-NEXT reads the start row. */
FUNCTION placeStart RETURNS LOGICAL (INPUT phQuery AS HANDLE, INPUT pcStart AS CHARACTER):
    DEFINE VARIABLE rRow AS ROWID NO-UNDO.

    rRow = TO-ROWID(pcStart) NO-ERROR.
    IF rRow = ? THEN RETURN FALSE.
    phQuery:REPOSITION-TO-ROWID(rRow) NO-ERROR.
    RETURN NOT ERROR-STATUS:ERROR.
END FUNCTION.

PROCEDURE doRows:
    DEFINE INPUT PARAMETER pcLine AS CHARACTER NO-UNDO.

    DEFINE VARIABLE hBuf     AS HANDLE    NO-UNDO.
    DEFINE VARIABLE hQuery   AS HANDLE    NO-UNDO.
    DEFINE VARIABLE cIndex   AS CHARACTER NO-UNDO INITIAL "".
    DEFINE VARIABLE cBad     AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cCursor  AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cStart   AS CHARACTER NO-UNDO.
    DEFINE VARIABLE lBack    AS LOGICAL   NO-UNDO.
    DEFINE VARIABLE lMore    AS LOGICAL   NO-UNDO.
    DEFINE VARIABLE lScan    AS LOGICAL   NO-UNDO.
    DEFINE VARIABLE lPartial AS LOGICAL   NO-UNDO.
    DEFINE VARIABLE iLimit   AS INTEGER   NO-UNDO.
    DEFINE VARIABLE iReads   AS INTEGER   NO-UNDO.
    DEFINE VARIABLE iUntil   AS INT64     NO-UNDO.
    DEFINE VARIABLE cNear    AS CHARACTER NO-UNDO.
    DEFINE VARIABLE cFar     AS CHARACTER NO-UNDO.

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
    ASSIGN cCursor = wireField(pcLine, 6) lBack = wireField(pcLine, 7) = "previous"
           cStart = wireField(pcLine, 9).
    iLimit = INTEGER(wireField(pcLine, 8)) NO-ERROR.
    IF iLimit = ? OR iLimit < 1 THEN iLimit = 1.
    IF iLimit > giRowsMax THEN iLimit = giRowsMax.
    iReads = INTEGER(wireField(pcLine, 10)) NO-ERROR.
    IF iReads = ? OR iReads < 1 OR iReads > giListMax THEN iReads = giListMax.
    iUntil = INTEGER(wireField(pcLine, 11)) NO-ERROR.
    IF iUntil = ? OR iUntil < 1 OR iUntil > 60000 THEN iUntil = 10000.
    iUntil = ETIME + iUntil.
    IF (cCursor <> "" AND NOT isCursor(cCursor)) OR (cStart <> "" AND NOT isCursor(cStart)) THEN DO:
        RUN refuseWith("The page position is not valid.").
        RETURN.
    END.
    RUN addFields(hBuf, fromText(wireField(pcLine, 5)), OUTPUT cBad).
    IF cBad <> "" THEN DO:
        RUN refuseWith("There is no field " + cBad + ".").
        RETURN.
    END.
    cBad = readFilters(hBuf, pcLine).
    IF cBad <> "" THEN DO:
        RUN refuseWith(cBad).
        RETURN.
    END.
    hQuery = pageQuery(hBuf, cIndex, OUTPUT lScan, OUTPUT cBad).
    IF hQuery = ? THEN DO:
        RUN refuseWith(cBad).
        RETURN.
    END.
    IF cCursor <> "" AND NOT placeAt(hQuery, cCursor, lBack) THEN DO:
        RUN refuseWith("That row is gone. Go back to the first page.").
        RETURN.
    END.
    IF cCursor = "" AND cStart <> "" AND NOT lBack AND NOT placeStart(hQuery, cStart) THEN DO:
        RUN refuseWith("That row is gone. Go back to the first page.").
        RETURN.
    END.
    RUN collectRows(hQuery, lBack, cCursor = "" AND cStart = "", iLimit, lScan, iReads, iUntil,
                    OUTPUT lMore, OUTPUT lPartial).
    RUN sendRows(hBuf).
    /* The cursor on the side the page came from, and the one it goes on to. */
    cNear = IF cCursor <> "" THEN rowidText(lBack, FALSE)
            ELSE IF cStart <> "" AND NOT lBack THEN cStart ELSE "".
    cFar = IF NOT lMore THEN "" ELSE rowidText(NOT lBack, lPartial).
    cBad = hQuery:INDEX-INFORMATION(1).
    cBad = IF cBad = ? THEN "" ELSE IF ENTRY(1, cBad) = "WHOLE-INDEX" AND NUM-ENTRIES(cBad) > 1
           THEN ENTRY(2, cBad) ELSE ENTRY(1, cBad).
    RUN sendLine("OK" + gcTab + (IF lBack THEN cNear ELSE cFar) + gcTab
                 + (IF lBack THEN cFar ELSE cNear) + gcTab + (IF lScan THEN "scan" ELSE "")
                 + gcTab + (IF lPartial THEN "partial" ELSE "") + gcTab + toWire(cBad)).
END PROCEDURE.
