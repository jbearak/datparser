/* Header: CDC'S style note with an apostrophe */
PROC FORMAT;
VALUE af 1='One' 9='Refused';
VALUE bf 98='DK' 99='Unknown';
RUN;
DATA;
INFILE 'x.dat' LRECL=20;
INPUT ID 1-3 A 4 B 5-6 C 7 D 8 E 9 F 10 G 11 H 12 I 13 J 14 K 15 S $ 16-17;
FORMAT A af. B bf.;
* MISSING VALUE RECODES;
/*
IF (A = 9) THEN A = .;
IF (B = 98 OR B = 99) THEN B = .;
*/
/* IF C = 7 THEN C = .; */
* IF D = 8 THEN D = .;
/* Prose: if E is 6 then E = . would be set; don't */
/* IF F = 5 THEN F = .A; */
/* IF G IN (3, 4) THEN G = .; */
/* IF H >= 7 THEN H = .; */
/* IF A = 1 THEN I = .; */
/* IF J = 2 THEN J = 3; IF J = 9 THEN J = .; */
IF K = 4 /* OR K = 5 */ THEN K = .;
/* IF S = 'zz' THEN S = ' '; */
/* IF C = 7 THEN C = .; */
IF C = 7 THEN C = .;
RUN;
